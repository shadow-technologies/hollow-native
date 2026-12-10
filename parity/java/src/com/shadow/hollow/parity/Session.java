// SPDX-License-Identifier: Apache-2.0

package com.shadow.hollow.parity;

import com.netflix.hollow.api.consumer.HollowConsumer;
import com.netflix.hollow.api.custom.HollowAPI;
import com.netflix.hollow.api.consumer.fs.HollowFilesystemBlobRetriever;
import com.netflix.hollow.core.read.engine.HollowBlobReader;
import com.netflix.hollow.core.read.engine.HollowReadStateEngine;
import com.netflix.hollow.core.read.filter.TypeFilter;
import java.io.BufferedInputStream;
import java.io.InputStream;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.List;
import java.util.Map;

/**
 * A consumer-side session over a blob directory, driven by protocol steps:
 *
 * <ul>
 *   <li>{@code snapshot:<v>} — load {@code snapshot-<v>} into a fresh state (blob reader API)
 *   <li>{@code delta:<from>-<to>} / {@code reversedelta:<from>-<to>} — apply that blob to the state
 *   <li>{@code refresh:<v>} — move to version v through the consumer API (update planning included)
 * </ul>
 */
final class Session {
    private final Path blobs;
    private final TypeFilter filter;
    private HollowReadStateEngine engine;
    private HollowBlobReader reader;
    private HollowConsumer consumer;
    /** Version reached through the consumer API, or {@code Long.MIN_VALUE} for reader-level steps. */
    long consumerVersion = Long.MIN_VALUE;
    /** The blob transitions the consumer made during the latest refresh step, in order. */
    final List<String> transitions = new ArrayList<>();

    Session(Path blobs, TypeFilter filter) {
        this.blobs = blobs;
        this.filter = filter;
    }

    HollowReadStateEngine engine() {
        return engine;
    }

    void apply(String step) throws Exception {
        int colon = step.indexOf(':');
        String kind = step.substring(0, colon);
        String arg = step.substring(colon + 1);
        switch (kind) {
            case "snapshot":
                engine = new HollowReadStateEngine();
                reader = new HollowBlobReader(engine);
                try (InputStream is = open("snapshot-" + arg)) {
                    if (filter != null) {
                        reader.readSnapshot(is, filter);
                    } else {
                        reader.readSnapshot(is);
                    }
                }
                break;
            case "delta":
            case "reversedelta":
                if (reader == null) {
                    throw new IllegalStateException(kind + " step before any snapshot");
                }
                try (InputStream is = open(kind + "-" + arg)) {
                    reader.applyDelta(is);
                }
                break;
            case "refresh":
                if (consumer == null) {
                    HollowConsumer.Builder<?> b = HollowConsumer.withBlobRetriever(new HollowFilesystemBlobRetriever(blobs));
                    if (filter != null) {
                        b = b.withTypeFilter(filter);
                    }
                    consumer = b.withRefreshListener(new HollowConsumer.AbstractRefreshListener() {
                        @Override
                        public void snapshotApplied(HollowAPI api, HollowReadStateEngine stateEngine, long version) {
                            transitions.add("snapshot:" + version);
                        }

                        @Override
                        public void deltaApplied(HollowAPI api, HollowReadStateEngine stateEngine, long version) {
                            transitions.add("delta:" + version);
                        }
                    }).build();
                }
                transitions.clear();
                consumer.triggerRefreshTo(Long.parseLong(arg));
                engine = consumer.getStateEngine();
                consumerVersion = consumer.getCurrentVersionId();
                break;
            default:
                throw new IllegalArgumentException("unknown step " + step);
        }
    }

    private InputStream open(String name) throws Exception {
        return new BufferedInputStream(Files.newInputStream(blobs.resolve(name)), 1 << 16);
    }

    /** Builds a type filter from an ordered rule list (see parity/README.md), or null when no file. */
    static TypeFilter loadFilter(String path) throws Exception {
        if (path == null) {
            return null;
        }
        Object json = Json.parse(new String(Files.readAllBytes(java.nio.file.Paths.get(path)), StandardCharsets.UTF_8));
        TypeFilter.Builder b = TypeFilter.newTypeFilter();
        for (Object r : Json.array(Json.object(json).get("rules"))) {
            Map<String, Object> rule = Json.object(r);
            String op = (String) rule.get("op");
            String type = (String) rule.get("type");
            String field = (String) rule.get("field");
            switch (op) {
                case "includeAll":
                    b = b.includeAll();
                    break;
                case "excludeAll":
                    b = b.excludeAll();
                    break;
                case "include":
                    b = field == null ? b.include(type) : b.include(type, field);
                    break;
                case "includeRecursive":
                    b = field == null ? b.includeRecursive(type) : b.includeRecursive(type, field);
                    break;
                case "exclude":
                    b = field == null ? b.exclude(type) : b.exclude(type, field);
                    break;
                case "excludeRecursive":
                    b = field == null ? b.excludeRecursive(type) : b.excludeRecursive(type, field);
                    break;
                default:
                    throw new IllegalArgumentException("unknown filter op " + op);
            }
        }
        return b.build();
    }
}
