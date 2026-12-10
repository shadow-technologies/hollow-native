// SPDX-License-Identifier: Apache-2.0

package com.shadow.hollow.parity;

import com.netflix.hollow.core.schema.HollowSchema;
import com.netflix.hollow.core.schema.HollowSchemaParser;
import java.io.BufferedReader;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;

/** A parity scenario: a data model plus the full top-level dataset for each producer cycle. */
final class Scenario {
    /** One top-level record to add in a cycle. */
    static final class Rec {
        final String type;
        final Object data;

        Rec(String type, Object data) {
            this.type = type;
            this.data = data;
        }
    }

    static final class Cycle {
        long version;
        /** The data model in effect from this cycle on, or null when it does not change here. */
        String schema;
        private List<Rec> inline;
        private Path file;

        /** Loads the cycle's records (inline, or from its JSONL file). */
        List<Rec> records() throws IOException {
            if (inline != null) {
                return inline;
            }
            List<Rec> out = new ArrayList<>();
            try (BufferedReader r = Files.newBufferedReader(file, StandardCharsets.UTF_8)) {
                String line;
                while ((line = r.readLine()) != null) {
                    if (!line.isEmpty()) {
                        out.add(rec(Json.parse(line)));
                    }
                }
            }
            return out;
        }
    }

    String name;
    List<HollowSchema> schemas;
    final Map<String, Integer> numShards = new LinkedHashMap<>();
    long targetMaxTypeShardSize;
    boolean typeResharding;
    final List<Cycle> cycles = new ArrayList<>();

    /**
     * Switches to the data model in effect at cycle {@code from}; a producer has one data model,
     * so cycles [from, to) must not span a change.
     */
    void useSchemaAt(int from, int to) throws IOException {
        for (int i = 0; i <= from && i < cycles.size(); i++) {
            if (cycles.get(i).schema != null) {
                schemas = HollowSchemaParser.parseCollectionOfSchemas(cycles.get(i).schema);
            }
        }
        for (int i = from + 1; i < to; i++) {
            if (cycles.get(i).schema != null) {
                throw new IllegalArgumentException("cycles " + from + ".." + to + " span a data model change at cycle " + i + "; produce them separately");
            }
        }
    }

    static Scenario load(Path path) throws IOException {
        Map<String, Object> root = Json.object(Json.parse(new String(Files.readAllBytes(path), StandardCharsets.UTF_8)));
        Scenario s = new Scenario();
        s.name = (String) root.get("name");
        s.schemas = HollowSchemaParser.parseCollectionOfSchemas((String) root.get("schema"));
        if (root.get("numShards") != null) {
            for (Map.Entry<String, Object> e : Json.object(root.get("numShards")).entrySet()) {
                s.numShards.put(e.getKey(), (int) ((Json.Num) e.getValue()).asLong());
            }
        }
        s.typeResharding = Boolean.TRUE.equals(root.get("typeResharding"));
        if (root.get("targetMaxTypeShardSize") != null) {
            s.targetMaxTypeShardSize = ((Json.Num) root.get("targetMaxTypeShardSize")).asLong();
        }
        for (Object c : Json.array(root.get("cycles"))) {
            Map<String, Object> cm = Json.object(c);
            Cycle cycle = new Cycle();
            cycle.version = ((Json.Num) cm.get("version")).asLong();
            cycle.schema = (String) cm.get("schema");
            if (cm.get("recordsFile") != null) {
                cycle.file = path.resolveSibling((String) cm.get("recordsFile"));
            } else {
                cycle.inline = new ArrayList<>();
                for (Object r : Json.array(cm.get("records"))) {
                    cycle.inline.add(rec(r));
                }
            }
            s.cycles.add(cycle);
        }
        return s;
    }

    private static Rec rec(Object json) {
        Map<String, Object> m = Json.object(json);
        return new Rec((String) m.get("type"), m.get("data"));
    }
}
