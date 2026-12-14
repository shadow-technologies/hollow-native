// SPDX-License-Identifier: Apache-2.0

package com.shadow.hollow.parity;

import com.netflix.hollow.api.consumer.fs.HollowFilesystemBlobRetriever;
import com.netflix.hollow.api.producer.HollowProducer;
import com.netflix.hollow.api.producer.fs.HollowFilesystemPublisher;
import com.netflix.hollow.core.index.HollowHashIndex;
import com.netflix.hollow.core.index.HollowHashIndexResult;
import com.netflix.hollow.core.index.HollowPrimaryKeyIndex;
import com.netflix.hollow.core.index.key.PrimaryKey;
import com.netflix.hollow.core.read.engine.HollowReadStateEngine;
import com.netflix.hollow.core.read.engine.HollowTypeReadState;
import com.netflix.hollow.core.read.engine.map.HollowMapTypeReadState;
import com.netflix.hollow.core.read.engine.set.HollowSetTypeReadState;
import com.netflix.hollow.core.read.iterator.HollowOrdinalIterator;
import com.netflix.hollow.core.schema.HollowListSchema;
import com.netflix.hollow.core.schema.HollowMapSchema;
import com.netflix.hollow.core.schema.HollowObjectSchema;
import com.netflix.hollow.core.schema.HollowObjectSchema.FieldType;
import com.netflix.hollow.core.schema.HollowSchema;
import com.netflix.hollow.core.schema.HollowSetSchema;
import com.netflix.hollow.core.write.HollowListTypeWriteState;
import com.netflix.hollow.core.write.HollowMapTypeWriteState;
import com.netflix.hollow.core.write.HollowObjectTypeWriteState;
import com.netflix.hollow.core.write.HollowSetTypeWriteState;
import com.netflix.hollow.core.write.HollowWriteStateEngine;
import java.io.BufferedReader;
import java.io.BufferedWriter;
import java.io.InputStreamReader;
import java.io.PrintStream;
import java.io.PrintWriter;
import java.io.StringWriter;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.Paths;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.logging.Level;
import java.util.logging.Logger;

/**
 * Reference (Java Hollow) implementation of the parity driver protocol described in
 * parity/README.md. Every implementation under test ships a driver with the same commands.
 */
public final class Main {
    private Main() {}

    public static void main(String[] args) throws Exception {
        Logger.getLogger("com.netflix.hollow").setLevel(Level.SEVERE);
        Logger.getLogger("").setLevel(Level.SEVERE);
        if (args.length == 1 && args[0].equals("serve")) {
            serve();
            return;
        }
        try {
            run(args);
        } catch (Throwable t) {
            t.printStackTrace();
            System.exit(1);
        }
    }

    /** Runs one argv per stdin line (a JSON string array); answers one JSON status line each. */
    private static void serve() throws Exception {
        PrintStream out = System.out;
        System.setOut(System.err);
        BufferedReader in = new BufferedReader(new InputStreamReader(System.in, StandardCharsets.UTF_8));
        String line;
        while ((line = in.readLine()) != null) {
            List<Object> argv = Json.array(Json.parse(line));
            String[] args = new String[argv.size()];
            for (int i = 0; i < args.length; i++) {
                args[i] = (String) argv.get(i);
            }
            String status;
            try {
                run(args);
                status = "{\"ok\":true}";
            } catch (Throwable t) {
                StringWriter sw = new StringWriter();
                t.printStackTrace(new PrintWriter(sw));
                status = "{\"ok\":false,\"error\":" + Json.quote(sw.toString()) + "}";
            }
            out.println(status);
            out.flush();
        }
    }

    static void run(String[] args) throws Exception {
        if (args.length == 0) {
            throw new IllegalArgumentException("usage: <produce|produce-mapped|dump|query|bench|refresh|refresh-chain> ...");
        }
        Args a = new Args(Arrays.copyOfRange(args, 1, args.length));
        switch (args[0]) {
            case "produce":
                produce(a);
                break;
            case "produce-mapped":
                Mapped.produce(a);
                break;
            case "dump":
                dump(a);
                break;
            case "query":
                query(a);
                break;
            case "refresh-chain":
                Refresh.generate(a);
                break;
            case "refresh":
                Refresh.run(a);
                break;
            case "bench":
                Bench.run(a);
                break;
            default:
                throw new IllegalArgumentException("unknown command " + args[0]);
        }
    }

    /** Minimal {@code --flag value} parser; everything else is positional. */
    static final class Args {
        final Map<String, String> flags = new HashMap<>();
        final List<String> positional = new ArrayList<>();

        Args(String[] args) {
            for (int i = 0; i < args.length; i++) {
                if (args[i].startsWith("--")) {
                    flags.put(args[i].substring(2), args[++i]);
                } else {
                    positional.add(args[i]);
                }
            }
        }

        String require(String flag) {
            String v = flags.get(flag);
            if (v == null) {
                throw new IllegalArgumentException("missing --" + flag);
            }
            return v;
        }

        long getLong(String flag, long dflt) {
            String v = flags.get(flag);
            return v == null ? dflt : Long.parseLong(v);
        }
    }

    // ---- produce ------------------------------------------------------------------------------

    /**
     * produce --scenario FILE --out DIR [--from-cycle I] [--to-cycle J] [--restore-version V]
     *         [--incremental true]
     *
     * <p>Runs cycles [I, J) of the scenario through HollowProducer, publishing into DIR with the
     * standard filesystem layout. With --restore-version the producer first restores from DIR.
     * With --incremental the cycles go through HollowProducer.Incremental as mutations (the
     * records added, changed and removed since the previous cycle) instead of full repopulation.
     */
    private static void produce(Args a) throws Exception {
        Scenario scenario = Scenario.load(Paths.get(a.require("scenario")));
        Path out = Paths.get(a.require("out"));
        Files.createDirectories(out);
        int from = (int) a.getLong("from-cycle", 0);
        int to = (int) a.getLong("to-cycle", scenario.cycles.size());
        scenario.useSchemaAt(from, to);
        boolean incremental = "true".equals(a.flags.get("incremental"));
        Path staging = Files.createTempDirectory("hollow-parity-staging");
        try {
            HollowProducer.Builder<?> builder = producerBuilder(scenario, out, staging, from);
            HollowFilesystemBlobRetriever retriever = new HollowFilesystemBlobRetriever(out);
            String restore = a.flags.get("restore-version");
            if (incremental) {
                HollowProducer.Incremental producer = builder.buildIncremental();
                defineDataModel(producer.getWriteEngine(), scenario);
                producer.initializeDataModel(scenario.schemas.toArray(new HollowSchema[0]));
                if (restore != null) {
                    producer.restore(Long.parseLong(restore), retriever);
                }
                List<Scenario.Rec> previous = from > 0 ? scenario.cycles.get(from - 1).records() : new ArrayList<>();
                for (int i = from; i < to; i++) {
                    List<Scenario.Rec> records = scenario.cycles.get(i).records();
                    Incremental.runCycle(producer, previous, records);
                    previous = records;
                }
            } else {
                HollowProducer producer = builder.build();
                defineDataModel(producer.getWriteEngine(), scenario);
                producer.initializeDataModel(scenario.schemas.toArray(new HollowSchema[0]));
                if (restore != null) {
                    producer.restore(Long.parseLong(restore), retriever);
                }
                for (int i = from; i < to; i++) {
                    runCycle(producer, scenario.cycles.get(i).records());
                }
            }
        } finally {
            deleteTree(staging);
        }
    }

    private static void deleteTree(Path dir) throws java.io.IOException {
        try (java.util.stream.Stream<Path> paths = Files.walk(dir)) {
            paths.sorted(java.util.Comparator.reverseOrder()).forEach(p -> p.toFile().delete());
        }
    }

    /** Configures a producer that publishes into {@code out} and mints the scenario's versions. */
    private static HollowProducer.Builder<?> producerBuilder(Scenario scenario, Path out, Path staging, int firstCycle) {
        int[] cursor = {firstCycle};
        HollowProducer.Builder<?> b = HollowProducer.withPublisher(new HollowFilesystemPublisher(out))
                .withBlobStagingDir(staging.toFile())
                .withNumStatesBetweenSnapshots(0)
                .withVersionMinter(() -> scenario.cycles.get(cursor[0]++).version);
        if (scenario.targetMaxTypeShardSize > 0) {
            b = b.withTargetMaxTypeShardSize(scenario.targetMaxTypeShardSize);
        }
        if (scenario.typeResharding) {
            b = b.withTypeResharding(true);
        }
        return b;
    }

    /** Registers the types whose shard count the scenario pins; the rest are added by the producer. */
    private static void defineDataModel(HollowWriteStateEngine engine, Scenario scenario) {
        for (HollowSchema schema : scenario.schemas) {
            Integer shards = scenario.numShards.get(schema.getName());
            if (shards == null) {
                continue;
            }
            switch (schema.getSchemaType()) {
                case OBJECT:
                    engine.addTypeState(new HollowObjectTypeWriteState((HollowObjectSchema) schema, shards));
                    break;
                case LIST:
                    engine.addTypeState(new HollowListTypeWriteState((HollowListSchema) schema, shards));
                    break;
                case SET:
                    engine.addTypeState(new HollowSetTypeWriteState((HollowSetSchema) schema, shards));
                    break;
                case MAP:
                    engine.addTypeState(new HollowMapTypeWriteState((HollowMapSchema) schema, shards));
                    break;
                default:
                    throw new IllegalStateException();
            }
        }
    }

    static void runCycle(HollowProducer producer, List<Scenario.Rec> records) {
        producer.runCycle(state -> {
            Ingest ingest = new Ingest(state.getStateEngine());
            for (Scenario.Rec rec : records) {
                ingest.add(rec.type, rec.data);
            }
        });
    }

    // ---- dump ---------------------------------------------------------------------------------

    /**
     * dump --blobs DIR --out DIR [--filter FILE] [--mode ordinal|logical|both] STEP...
     *
     * <p>Applies the steps in order and writes {@code step-<i>.ordinal.dump},
     * {@code step-<i>.checksum.dump} and {@code step-<i>.logical.dump} after each. A failing step writes {@code step-<i>.error}
     * and ends the session (later steps produce nothing).
     */
    private static void dump(Args a) throws Exception {
        Path out = Paths.get(a.require("out"));
        Files.createDirectories(out);
        String mode = a.flags.getOrDefault("mode", "both");
        Session session = new Session(Paths.get(a.require("blobs")), Session.loadFilter(a.flags.get("filter")));
        for (int i = 0; i < a.positional.size(); i++) {
            try {
                session.apply(a.positional.get(i));
            } catch (Throwable t) {
                Files.write(out.resolve("step-" + i + ".error"), String.valueOf(t).getBytes(StandardCharsets.UTF_8));
                return;
            }
            Dump dump = new Dump(session.engine());
            if (!mode.equals("logical")) {
                dump.writeOrdinal(out.resolve("step-" + i + ".ordinal.dump"), session.consumerVersion, session.transitions);
                dump.writeChecksum(out.resolve("step-" + i + ".checksum.dump"));
            }
            if (!mode.equals("ordinal")) {
                dump.writeLogical(out.resolve("step-" + i + ".logical.dump"));
            }
        }
    }

    // ---- query --------------------------------------------------------------------------------

    /**
     * query --blobs DIR --queries FILE --out FILE [--filter FILE] STEP...
     *
     * <p>Applies the steps, then answers each index query against the final state.
     */
    private static void query(Args a) throws Exception {
        Session session = new Session(Paths.get(a.require("blobs")), Session.loadFilter(a.flags.get("filter")));
        for (String step : a.positional) {
            session.apply(step);
        }
        HollowReadStateEngine engine = session.engine();
        Object json = Json.parse(new String(Files.readAllBytes(Paths.get(a.require("queries"))), StandardCharsets.UTF_8));
        try (BufferedWriter w = Files.newBufferedWriter(Paths.get(a.require("out")), StandardCharsets.US_ASCII)) {
            w.write("#hollow-parity-query v1\n");
            int n = 0;
            for (Object q : Json.array(Json.object(json).get("queries"))) {
                Map<String, Object> query = Json.object(q);
                String kind = (String) query.get("kind");
                String type = (String) query.get("type");
                if (kind.equals("setFind") || kind.equals("mapFind")) {
                    w.write("query " + (n++) + " " + kind + " " + type + "\n");
                    findByHashKey(w, engine, kind, type, Json.array(query.get("keys")));
                    continue;
                }
                String[] fields = strings(query.get(kind.equals("hash") ? "match" : "fields"));
                FieldType[] fieldTypes = new FieldType[fields.length];
                for (int i = 0; i < fields.length; i++) {
                    fieldTypes[i] = PrimaryKey.getFieldType(engine, type, fields[i]);
                }
                w.write("query " + (n++) + " " + kind + " " + type + " " + String.join(",", fields) + "\n");
                if (kind.equals("primaryKey")) {
                    HollowPrimaryKeyIndex index = new HollowPrimaryKeyIndex(engine, type, fields);
                    w.write("duplicates " + index.containsDuplicates() + "\n");
                    for (Object k : Json.array(query.get("keys"))) {
                        w.write(keyText(k) + " -> " + index.getMatchingOrdinal(key(k, fieldTypes)) + "\n");
                    }
                } else if (kind.equals("hash")) {
                    HollowHashIndex index = new HollowHashIndex(engine, type, (String) query.get("select"), fields);
                    for (Object k : Json.array(query.get("keys"))) {
                        HollowHashIndexResult result = index.findMatches(key(k, fieldTypes));
                        List<Integer> ordinals = new ArrayList<>();
                        if (result != null) {
                            HollowOrdinalIterator it = result.iterator();
                            for (int o = it.next(); o != HollowOrdinalIterator.NO_MORE_ORDINALS; o = it.next()) {
                                ordinals.add(o);
                            }
                        }
                        ordinals.sort(null);
                        StringBuilder sb = new StringBuilder(keyText(k)).append(" -> [");
                        for (int i = 0; i < ordinals.size(); i++) {
                            sb.append(i > 0 ? "," : "").append(ordinals.get(i));
                        }
                        w.write(sb.append("]\n").toString());
                    }
                } else {
                    throw new IllegalArgumentException("unknown query kind " + kind);
                }
            }
        }
    }

    /**
     * Looks each key up, by the type's hash key, in every populated set (findElement) or map
     * (findEntry) of the type, and lists the records in which it was found.
     */
    private static void findByHashKey(BufferedWriter w, HollowReadStateEngine engine, String kind, String type, List<Object> keys) throws java.io.IOException {
        HollowTypeReadState state = engine.getTypeState(type);
        boolean set = kind.equals("setFind");
        PrimaryKey hashKey = set ? ((HollowSetSchema) state.getSchema()).getHashKey() : ((HollowMapSchema) state.getSchema()).getHashKey();
        FieldType[] types = new FieldType[hashKey.numFields()];
        for (int i = 0; i < types.length; i++) {
            types[i] = hashKey.getFieldType(engine, i);
        }
        java.util.BitSet populated = state.getPopulatedOrdinals();
        for (Object k : keys) {
            Object[] key = key(k, types);
            StringBuilder sb = new StringBuilder(keyText(k)).append(" -> [");
            boolean first = true;
            for (int ordinal = populated.nextSetBit(0); ordinal >= 0; ordinal = populated.nextSetBit(ordinal + 1)) {
                String found;
                if (set) {
                    int element = ((HollowSetTypeReadState) state).findElement(ordinal, key);
                    found = element < 0 ? null : String.valueOf(element);
                } else {
                    long entry = ((HollowMapTypeReadState) state).findEntry(ordinal, key);
                    found = entry == -1L ? null : (int) (entry >> 32) + "=" + (int) entry;
                }
                if (found != null) {
                    sb.append(first ? "" : ",").append(ordinal).append(':').append(found);
                    first = false;
                }
            }
            w.write(sb.append("]\n").toString());
        }
    }

    private static String[] strings(Object jsonArray) {
        List<Object> list = Json.array(jsonArray);
        String[] out = new String[list.size()];
        for (int i = 0; i < out.length; i++) {
            out[i] = (String) list.get(i);
        }
        return out;
    }

    /** Converts a JSON key tuple to the boxed types Hollow's index APIs expect. */
    static Object[] key(Object jsonTuple, FieldType[] types) {
        List<Object> tuple = Json.array(jsonTuple);
        Object[] out = new Object[tuple.size()];
        for (int i = 0; i < out.length; i++) {
            Object v = tuple.get(i);
            switch (types[i]) {
                case INT:
                case REFERENCE:
                    out[i] = (int) ((Json.Num) v).asLong();
                    break;
                case LONG:
                    out[i] = ((Json.Num) v).asLong();
                    break;
                case FLOAT:
                    out[i] = Float.parseFloat(v.toString());
                    break;
                case DOUBLE:
                    out[i] = Double.parseDouble(v.toString());
                    break;
                case BOOLEAN:
                case STRING:
                    out[i] = v;
                    break;
                case BYTES:
                    out[i] = Ingest.unhex((String) v);
                    break;
                default:
                    throw new IllegalStateException();
            }
        }
        return out;
    }

    /** Canonical text of a key tuple, identical across drivers. */
    static String keyText(Object jsonTuple) {
        StringBuilder sb = new StringBuilder("[");
        List<Object> tuple = Json.array(jsonTuple);
        for (int i = 0; i < tuple.size(); i++) {
            if (i > 0) {
                sb.append(',');
            }
            Object v = tuple.get(i);
            if (v instanceof String) {
                Json.quote(sb, (String) v);
            } else {
                sb.append(v);
            }
        }
        return sb.append(']').toString();
    }
}
