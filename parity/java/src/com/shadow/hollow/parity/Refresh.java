// SPDX-License-Identifier: Apache-2.0

package com.shadow.hollow.parity;

import com.netflix.hollow.core.schema.HollowObjectSchema;
import com.netflix.hollow.core.schema.HollowSchemaParser;
import com.netflix.hollow.core.util.HollowWriteStateCreator;
import com.netflix.hollow.core.write.HollowBlobWriter;
import com.netflix.hollow.core.write.HollowListWriteRecord;
import com.netflix.hollow.core.write.HollowObjectWriteRecord;
import com.netflix.hollow.core.write.HollowWriteStateEngine;
import java.io.BufferedOutputStream;
import java.lang.management.ManagementFactory;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.Arrays;
import java.util.List;

/** A single long-lived filesystem consumer, including planning and transition listeners. */
final class Refresh {
    private Refresh() {}

    /** Produce one rolling catalog, without materializing a scenario of every version in memory. */
    static void generate(Main.Args a) throws Exception {
        int records = Math.toIntExact(a.getLong("records", 0));
        int steps = Math.toIntExact(a.getLong("steps", 0));
        if (records <= 0 || steps <= 0) {
            throw new IllegalArgumentException("--records and --steps must be positive");
        }
        Path out = Files.createDirectory(Path.of(a.require("out")));
        HollowWriteStateEngine engine = new HollowWriteStateEngine();
        HollowWriteStateCreator.populateStateEngineWithTypeWriteStates(engine,
                HollowSchemaParser.parseCollectionOfSchemas(
                        "Movie @PrimaryKey(id) { long id; string title; int revision; Tags tags; }\n"
                        + "Tags List<Tag>;\nTag { string name; }\n"));
        HollowBlobWriter writer = new HollowBlobWriter(engine);
        HollowObjectWriteRecord movie = new HollowObjectWriteRecord((HollowObjectSchema) engine.getSchema("Movie"));
        HollowObjectWriteRecord tag = new HollowObjectWriteRecord((HollowObjectSchema) engine.getSchema("Tag"));
        HollowListWriteRecord tags = new HollowListWriteRecord();
        int[] ordinals = new int[256];
        for (long cycle = 0; cycle <= steps; cycle++) {
            if (cycle > 0) {
                engine.prepareForNextCycle();
            }
            for (int i = 0; i < ordinals.length; i++) {
                tag.reset();
                tag.setString("name", "Genre " + i);
                ordinals[i] = engine.add("Tag", tag);
            }
            // Replace 1% of the IDs per cycle, and revise 1/20 of the continuing titles.
            long first = cycle * Math.max(1, records / 100);
            for (long id = first; id < first + records; id++) {
                int revision = (int) ((id % 20 + cycle) / 20);
                tags.reset();
                tags.addElement(ordinals[(int) (id % ordinals.length)]);
                tags.addElement(ordinals[(int) ((id / ordinals.length + revision) % ordinals.length)]);
                movie.reset();
                movie.setLong("id", id);
                movie.setString("title", "Movie " + id);
                movie.setInt("revision", revision);
                movie.setReference("tags", engine.add("Tags", tags));
                engine.add("Movie", movie);
            }
            // HollowFilesystemBlobRetriever matches by prefix, so e.g. versions 1 and
            // 10 can collide. Even the longest int-sized chain stays at eleven digits.
            long version = 10_000_000_000L + cycle;
            String name = cycle == 0 ? "snapshot-" + version : "delta-" + (version - 1) + "-" + version;
            try (BufferedOutputStream stream = new BufferedOutputStream(Files.newOutputStream(out.resolve(name)))) {
                if (cycle == 0) {
                    writer.writeSnapshot(stream);
                } else {
                    writer.writeDelta(stream);
                }
            }
        }
    }

    /** The optional HotSpot counter excludes background and worker threads. */
    private static long threadBytes(java.lang.management.ThreadMXBean bean) {
        if (bean instanceof com.sun.management.ThreadMXBean) {
            com.sun.management.ThreadMXBean ext = (com.sun.management.ThreadMXBean) bean;
            if (ext.isThreadAllocatedMemorySupported() && ext.isThreadAllocatedMemoryEnabled()) {
                return ext.getThreadAllocatedBytes(Thread.currentThread().getId());
            }
        }
        return -1;
    }

    static void run(Main.Args a) throws Exception {
        List<String> versions = Files.readAllLines(Path.of(a.require("versions")));
        int warmup = Math.toIntExact(a.getLong("warmup", 0));
        if (warmup < 0 || warmup >= versions.size() - 1) {
            throw new IllegalArgumentException("need a snapshot and at least one measured delta after warm-up");
        }
        Session session = new Session(Path.of(a.require("blobs")), null);
        long[] ns = new long[versions.size() - 1 - warmup];
        long[] targets = new long[versions.size()];
        String[] steps = new String[versions.size()];
        String[] expected = new String[versions.size()];
        for (int i = 0; i < versions.size(); i++) {
            targets[i] = Long.parseLong(versions.get(i));
            steps[i] = "refresh:" + targets[i];
            expected[i] = (i == 0 ? "snapshot:" : "delta:") + targets[i];
        }
        java.lang.management.ThreadMXBean bean = ManagementFactory.getThreadMXBean();
        long before = -1;
        for (int i = 0; i < steps.length; i++) {
            if (i == warmup + 1) {
                before = threadBytes(bean);
            }
            long start = System.nanoTime();
            session.apply(steps[i]);
            if (i > warmup) {
                ns[i - warmup - 1] = System.nanoTime() - start;
            }
            if (session.consumerVersion != targets[i] || session.transitions.size() != 1
                    || !session.transitions.get(0).equals(expected[i])) {
                throw new IllegalStateException("expected a single " + expected[i] + ", got " + session.transitions);
            }
        }
        long after = threadBytes(bean);
        long bytes = before < 0 || after < before ? -1 : after - before;
        String digest = Long.toUnsignedString(Bench.scan(session.engine(), new long[1]));
        Files.writeString(Path.of(a.require("out")), "{\"ns\":" + Arrays.toString(ns)
                + ",\"digest\":\"" + digest + "\",\"version\":" + session.consumerVersion
                + ",\"threadAllocatedBytes\":" + bytes + "}\n");
    }
}
