// SPDX-License-Identifier: Apache-2.0

package com.shadow.hollow.parity;

import com.netflix.hollow.core.index.HollowHashIndex;
import com.netflix.hollow.core.index.HollowHashIndexResult;
import com.netflix.hollow.core.index.HollowPrimaryKeyIndex;
import com.netflix.hollow.core.read.engine.HollowBlobReader;
import com.netflix.hollow.core.read.engine.HollowReadStateEngine;
import com.netflix.hollow.core.read.engine.HollowTypeReadState;
import com.netflix.hollow.core.read.engine.list.HollowListTypeReadState;
import com.netflix.hollow.core.read.engine.map.HollowMapTypeReadState;
import com.netflix.hollow.core.read.engine.object.HollowObjectTypeReadState;
import com.netflix.hollow.core.read.engine.set.HollowSetTypeReadState;
import com.netflix.hollow.core.read.iterator.HollowMapEntryOrdinalIterator;
import com.netflix.hollow.core.read.iterator.HollowOrdinalIterator;
import com.netflix.hollow.core.schema.HollowObjectSchema;
import com.netflix.hollow.core.util.HollowWriteStateCreator;
import com.netflix.hollow.core.write.HollowBlobWriter;
import com.netflix.hollow.core.write.HollowWriteStateEngine;
import java.io.BufferedInputStream;
import java.io.ByteArrayOutputStream;
import java.io.InputStream;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.Paths;
import java.util.ArrayList;
import java.util.BitSet;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;

/**
 * bench --workload W --out FILE [--blobs DIR --snapshot V --deltas V1-V2,V2-V3] [--scenario FILE]
 *       [--type T --field F] [--iterations N]
 *
 * <p>Runs one performance workload and writes its measurements as JSON. The workloads and the
 * digest each one reports are specified in parity/README.md; every driver implements the same.
 */
final class Bench {
    private Bench() {}

    /** Keeps the measured state reachable while heap usage is sampled. */
    private static volatile Object retained;

    private static final class Result {
        final Map<String, long[]> phaseNanos = new LinkedHashMap<>();
        final Map<String, Long> phaseOps = new LinkedHashMap<>();
        final Map<String, Long> counters = new LinkedHashMap<>();
        long heapBytes = -1;
        long digest;

        String json(String workload) {
            StringBuilder sb = new StringBuilder("{\"workload\":").append(Json.quote(workload)).append(",\"phases\":{");
            boolean first = true;
            for (Map.Entry<String, long[]> e : phaseNanos.entrySet()) {
                sb.append(first ? "" : ",").append(Json.quote(e.getKey())).append(":{\"ops\":").append(phaseOps.get(e.getKey())).append(",\"ns\":[");
                for (int i = 0; i < e.getValue().length; i++) {
                    sb.append(i > 0 ? "," : "").append(e.getValue()[i]);
                }
                sb.append("]}");
                first = false;
            }
            sb.append("},\"counters\":{");
            first = true;
            for (Map.Entry<String, Long> e : counters.entrySet()) {
                sb.append(first ? "" : ",").append(Json.quote(e.getKey())).append(':').append(e.getValue());
                first = false;
            }
            return sb.append("},\"heapBytes\":").append(heapBytes).append(",\"peakRssBytes\":").append(peakRss())
                    .append(",\"digest\":\"").append(Long.toUnsignedString(digest)).append("\"}\n").toString();
        }
    }

    static void run(Main.Args a) throws Exception {
        String workload = a.require("workload");
        int iterations = (int) a.getLong("iterations", 5);
        Result r = new Result();
        switch (workload) {
            case "load-snapshot":
                loadSnapshot(a, iterations, r);
                break;
            case "apply-deltas":
                applyDeltas(a, iterations, r);
                break;
            case "read-all":
                readAll(a, iterations, r);
                break;
            case "primary-key-index":
                primaryKeyIndex(a, iterations, r);
                break;
            case "hash-index":
                hashIndex(a, iterations, r);
                break;
            case "produce":
                produce(a, iterations, r);
                break;
            case "populate-concurrent":
                populateConcurrent(a, iterations, r);
                break;
            default:
                throw new IllegalArgumentException("unknown workload " + workload);
        }
        Files.write(Paths.get(a.require("out")), r.json(workload).getBytes(StandardCharsets.UTF_8));
    }

    private static HollowReadStateEngine load(Path blobs, String version) throws Exception {
        HollowReadStateEngine engine = new HollowReadStateEngine();
        try (InputStream is = new BufferedInputStream(Files.newInputStream(blobs.resolve("snapshot-" + version)), 1 << 16)) {
            new HollowBlobReader(engine).readSnapshot(is);
        }
        return engine;
    }

    /**
     * The process's peak resident set size so far, from the kernel's high-water mark, or -1 where
     * /proc is unavailable (the suite then falls back to the exit rusage).
     */
    private static long peakRss() {
        try {
            for (String line : Files.readAllLines(Paths.get("/proc/self/status"))) {
                if (line.startsWith("VmHWM:")) {
                    return Long.parseLong(line.replaceAll("[^0-9]", "")) * 1024;
                }
            }
        } catch (Exception e) {
            // not Linux
        }
        return -1;
    }

    private static long usedHeap() {
        Runtime rt = Runtime.getRuntime();
        for (int i = 0; i < 3; i++) {
            System.gc();
        }
        return rt.totalMemory() - rt.freeMemory();
    }

    private static void loadSnapshot(Main.Args a, int iterations, Result r) throws Exception {
        Path blobs = Paths.get(a.require("blobs"));
        long[] ns = new long[iterations];
        HollowReadStateEngine engine = null;
        for (int i = 0; i < iterations; i++) {
            engine = null;
            long start = System.nanoTime();
            engine = load(blobs, a.require("snapshot"));
            ns[i] = System.nanoTime() - start;
        }
        r.phaseNanos.put("load", ns);
        r.phaseOps.put("load", 1L);
        retained = engine;
        r.heapBytes = usedHeap();
        r.digest = scan(engine, new long[1]);
    }

    private static void applyDeltas(Main.Args a, int iterations, Result r) throws Exception {
        Path blobs = Paths.get(a.require("blobs"));
        String[] deltas = a.require("deltas").split(",");
        long[] ns = new long[iterations];
        HollowReadStateEngine engine = null;
        for (int i = 0; i < iterations; i++) {
            engine = new HollowReadStateEngine();
            HollowBlobReader reader = new HollowBlobReader(engine);
            try (InputStream is = new BufferedInputStream(Files.newInputStream(blobs.resolve("snapshot-" + a.require("snapshot"))), 1 << 16)) {
                reader.readSnapshot(is);
            }
            long start = System.nanoTime();
            for (String delta : deltas) {
                try (InputStream is = new BufferedInputStream(Files.newInputStream(blobs.resolve("delta-" + delta)), 1 << 16)) {
                    reader.applyDelta(is);
                }
            }
            ns[i] = System.nanoTime() - start;
        }
        r.phaseNanos.put("apply", ns);
        r.phaseOps.put("apply", (long) deltas.length);
        retained = engine;
        r.heapBytes = usedHeap();
        r.digest = scan(engine, new long[1]);
    }

    private static void readAll(Main.Args a, int iterations, Result r) throws Exception {
        HollowReadStateEngine engine = load(Paths.get(a.require("blobs")), a.require("snapshot"));
        retained = engine;
        long[] ns = new long[iterations];
        long[] ops = new long[1];
        for (int i = 0; i < iterations; i++) {
            ops[0] = 0;
            long start = System.nanoTime();
            r.digest = scan(engine, ops);
            ns[i] = System.nanoTime() - start;
        }
        r.phaseNanos.put("scan", ns);
        r.phaseOps.put("scan", ops[0]);
        r.heapBytes = usedHeap();
    }

    /**
     * Reads every field of every populated record, folding the values into a digest (the algorithm
     * is specified in parity/README.md). ops[0] receives the number of values read.
     */
    static long scan(HollowReadStateEngine engine, long[] ops) {
        List<HollowTypeReadState> types = new ArrayList<>(engine.getTypeStates());
        types.sort((x, y) -> x.getSchema().getName().compareTo(y.getSchema().getName()));
        long d = 0;
        long n = 0;
        for (HollowTypeReadState t : types) {
            BitSet populated = t.getPopulatedOrdinals();
            switch (t.getSchema().getSchemaType()) {
                case OBJECT: {
                    HollowObjectTypeReadState o = (HollowObjectTypeReadState) t;
                    HollowObjectSchema schema = o.getSchema();
                    int numFields = schema.numFields();
                    HollowObjectSchema.FieldType[] fieldTypes = new HollowObjectSchema.FieldType[numFields];
                    for (int f = 0; f < numFields; f++) {
                        fieldTypes[f] = schema.getFieldType(f);
                    }
                    for (int ordinal = populated.nextSetBit(0); ordinal >= 0; ordinal = populated.nextSetBit(ordinal + 1)) {
                        for (int f = 0; f < numFields; f++) {
                            long v;
                            switch (fieldTypes[f]) {
                                case INT: {
                                    int x = o.readInt(ordinal, f);
                                    v = x == Integer.MIN_VALUE ? 7 : x;
                                    break;
                                }
                                case LONG: {
                                    long x = o.readLong(ordinal, f);
                                    v = x == Long.MIN_VALUE ? 7 : x;
                                    break;
                                }
                                case REFERENCE: {
                                    int x = o.readOrdinal(ordinal, f);
                                    v = x < 0 ? 7 : x;
                                    break;
                                }
                                case BOOLEAN: {
                                    Boolean x = o.readBoolean(ordinal, f);
                                    v = x == null ? 7 : (x ? 1 : 2);
                                    break;
                                }
                                case FLOAT: {
                                    float x = o.readFloat(ordinal, f);
                                    v = o.isNull(ordinal, f) ? 7 : (Float.floatToRawIntBits(x) & 0xFFFFFFFFL);
                                    break;
                                }
                                case DOUBLE: {
                                    double x = o.readDouble(ordinal, f);
                                    v = o.isNull(ordinal, f) ? 7 : Double.doubleToRawLongBits(x);
                                    break;
                                }
                                case STRING: {
                                    String x = o.readString(ordinal, f);
                                    v = x == null ? 7 : 1000 + x.codePointCount(0, x.length());
                                    break;
                                }
                                default: {
                                    byte[] x = o.readBytes(ordinal, f);
                                    v = x == null ? 7 : 1000 + x.length;
                                    break;
                                }
                            }
                            d = d * 31 + v;
                        }
                        n += numFields;
                    }
                    break;
                }
                case LIST: {
                    HollowListTypeReadState l = (HollowListTypeReadState) t;
                    for (int ordinal = populated.nextSetBit(0); ordinal >= 0; ordinal = populated.nextSetBit(ordinal + 1)) {
                        int size = l.size(ordinal);
                        d = d * 31 + size;
                        for (int i = 0; i < size; i++) {
                            d = d * 31 + l.getElementOrdinal(ordinal, i);
                        }
                        n += size + 1;
                    }
                    break;
                }
                case SET: {
                    HollowSetTypeReadState s = (HollowSetTypeReadState) t;
                    for (int ordinal = populated.nextSetBit(0); ordinal >= 0; ordinal = populated.nextSetBit(ordinal + 1)) {
                        long sum = 0;
                        long size = 0;
                        HollowOrdinalIterator it = s.ordinalIterator(ordinal);
                        for (int e = it.next(); e != HollowOrdinalIterator.NO_MORE_ORDINALS; e = it.next()) {
                            sum += e;
                            size++;
                        }
                        d = (d * 31 + size) * 31 + sum;
                        n += size + 1;
                    }
                    break;
                }
                default: {
                    HollowMapTypeReadState m = (HollowMapTypeReadState) t;
                    for (int ordinal = populated.nextSetBit(0); ordinal >= 0; ordinal = populated.nextSetBit(ordinal + 1)) {
                        long sum = 0;
                        long size = 0;
                        HollowMapEntryOrdinalIterator it = m.ordinalIterator(ordinal);
                        while (it.next()) {
                            sum += it.getKey() * 31L + it.getValue();
                            size++;
                        }
                        d = (d * 31 + size) * 31 + sum;
                        n += size + 1;
                    }
                    break;
                }
            }
        }
        ops[0] = n;
        return d;
    }

    private static void primaryKeyIndex(Main.Args a, int iterations, Result r) throws Exception {
        HollowReadStateEngine engine = load(Paths.get(a.require("blobs")), a.require("snapshot"));
        retained = engine;
        String type = a.require("type");
        String field = a.require("field");
        HollowObjectTypeReadState state = (HollowObjectTypeReadState) engine.getTypeState(type);
        int fieldIdx = state.getSchema().getPosition(field);
        // Keys: every live value of the (long) key field, each followed by a guaranteed miss.
        BitSet populated = state.getPopulatedOrdinals();
        long[] keys = new long[populated.cardinality() * 2];
        int k = 0;
        for (int ordinal = populated.nextSetBit(0); ordinal >= 0; ordinal = populated.nextSetBit(ordinal + 1)) {
            long key = state.readLong(ordinal, fieldIdx);
            keys[k++] = key;
            keys[k++] = -key - 1;
        }
        long[] build = new long[iterations];
        long[] lookup = new long[iterations];
        HollowPrimaryKeyIndex index = null;
        for (int i = 0; i < iterations; i++) {
            if (i > 0) {
                // A fresh state per iteration, so no build reuses earlier work.
                retained = engine = load(Paths.get(a.require("blobs")), a.require("snapshot"));
            }
            long start = System.nanoTime();
            index = new HollowPrimaryKeyIndex(engine, type, field);
            build[i] = System.nanoTime() - start;
            long d = 0;
            start = System.nanoTime();
            for (long key : keys) {
                d = d * 31 + index.getMatchingOrdinal(key);
            }
            lookup[i] = System.nanoTime() - start;
            r.digest = d;
        }
        r.phaseNanos.put("build", build);
        r.phaseOps.put("build", 1L);
        r.phaseNanos.put("lookup", lookup);
        r.phaseOps.put("lookup", (long) keys.length);
        // Index memory: a fresh state without the index, then with it.
        index = null;
        retained = engine = load(Paths.get(a.require("blobs")), a.require("snapshot"));
        long base = usedHeap();
        retained = new Object[] {engine, new HollowPrimaryKeyIndex(engine, type, field)};
        r.heapBytes = usedHeap();
        r.counters.put("indexHeapBytes", r.heapBytes - base);
    }

    private static void hashIndex(Main.Args a, int iterations, Result r) throws Exception {
        HollowReadStateEngine engine = load(Paths.get(a.require("blobs")), a.require("snapshot"));
        retained = engine;
        String type = a.require("type");
        String field = a.require("field");
        HollowObjectTypeReadState state = (HollowObjectTypeReadState) engine.getTypeState(type);
        int fieldIdx = state.getSchema().getPosition(field);
        // Keys: the (int) field value of every live record, so hot values are looked up often.
        BitSet populated = state.getPopulatedOrdinals();
        int[] keys = new int[populated.cardinality()];
        int k = 0;
        for (int ordinal = populated.nextSetBit(0); ordinal >= 0; ordinal = populated.nextSetBit(ordinal + 1)) {
            keys[k++] = state.readInt(ordinal, fieldIdx);
        }
        long[] build = new long[iterations];
        long[] lookup = new long[iterations];
        HollowHashIndex index = null;
        for (int i = 0; i < iterations; i++) {
            if (i > 0) {
                // A fresh state per iteration, so no build reuses earlier work.
                retained = engine = load(Paths.get(a.require("blobs")), a.require("snapshot"));
            }
            long start = System.nanoTime();
            index = new HollowHashIndex(engine, type, "", field);
            build[i] = System.nanoTime() - start;
            long d = 0;
            start = System.nanoTime();
            for (int key : keys) {
                HollowHashIndexResult result = index.findMatches(key);
                if (result == null) {
                    d = d * 31 + 7;
                    continue;
                }
                long sum = 0;
                HollowOrdinalIterator it = result.iterator();
                for (int o = it.next(); o != HollowOrdinalIterator.NO_MORE_ORDINALS; o = it.next()) {
                    sum += o;
                }
                d = (d * 31 + result.numResults()) * 31 + sum;
            }
            lookup[i] = System.nanoTime() - start;
            r.digest = d;
        }
        r.phaseNanos.put("build", build);
        r.phaseOps.put("build", 1L);
        r.phaseNanos.put("lookup", lookup);
        r.phaseOps.put("lookup", (long) keys.length);
        // Index memory: a fresh state without the index, then with it.
        index = null;
        retained = engine = load(Paths.get(a.require("blobs")), a.require("snapshot"));
        long base = usedHeap();
        retained = new Object[] {engine, new HollowHashIndex(engine, type, "", field)};
        r.heapBytes = usedHeap();
        r.counters.put("indexHeapBytes", r.heapBytes - base);
    }

    /**
     * Produces the scenario's first two cycles with the write engine: populate + snapshot, then
     * populate + delta + reverse delta. Parsing the scenario is not timed.
     */
    private static void produce(Main.Args a, int iterations, Result r) throws Exception {
        Scenario scenario = Scenario.load(Paths.get(a.require("scenario")));
        List<Scenario.Rec> first = scenario.cycles.get(0).records();
        List<Scenario.Rec> second = scenario.cycles.size() > 1 ? scenario.cycles.get(1).records() : null;
        long[] snapshotNs = new long[iterations];
        long[] deltaNs = new long[iterations];
        // The parsed input dwarfs the write state, so memory is reported as growth over it.
        retained = null;
        long baseHeap = usedHeap();
        for (int i = 0; i < iterations; i++) {
            retained = null;
            HollowWriteStateEngine engine = new HollowWriteStateEngine();
            retained = engine;
            HollowWriteStateCreator.populateStateEngineWithTypeWriteStates(engine, scenario.schemas);
            HollowBlobWriter writer = new HollowBlobWriter(engine);
            ByteArrayOutputStream out = new ByteArrayOutputStream(1 << 20);

            long start = System.nanoTime();
            populate(engine, first);
            writer.writeSnapshot(out);
            snapshotNs[i] = System.nanoTime() - start;
            r.counters.put("snapshotBytes", (long) out.size());
            r.digest = r.digest * 31 + populatedTotal(engine);

            if (second != null) {
                out.reset();
                start = System.nanoTime();
                engine.prepareForNextCycle();
                populate(engine, second);
                writer.writeDelta(out);
                int deltaBytes = out.size();
                writer.writeReverseDelta(out);
                deltaNs[i] = System.nanoTime() - start;
                r.counters.put("deltaBytes", (long) deltaBytes);
                r.counters.put("reverseDeltaBytes", (long) (out.size() - deltaBytes));
                r.digest = r.digest * 31 + populatedTotal(engine);
            }
        }
        r.phaseNanos.put("snapshot-cycle", snapshotNs);
        r.phaseOps.put("snapshot-cycle", (long) first.size());
        if (second != null) {
            r.phaseNanos.put("delta-cycle", deltaNs);
            r.phaseOps.put("delta-cycle", (long) second.size());
        }
        r.heapBytes = Math.max(1, usedHeap() - baseHeap);
        // Keep the input reachable to here, so it is in both heap readings.
        r.counters.put("inputRecords", (long) first.size() + (second == null ? 0 : second.size()));
    }

    /**
     * Populates one write state with the scenario's first cycle from one thread and then, into a
     * fresh state, from --workers threads that each add a contiguous share of the records.
     */
    private static void populateConcurrent(Main.Args a, int iterations, Result r) throws Exception {
        Scenario scenario = Scenario.load(Paths.get(a.require("scenario")));
        List<Scenario.Rec> records = scenario.cycles.get(0).records();
        int workers = (int) a.getLong("workers", 4);
        long[] single = new long[iterations];
        long[] parallel = new long[iterations];
        for (int i = 0; i < iterations; i++) {
            long[] elapsed = new long[1];
            long want = populatedTotal(populateWith(scenario, records, 1, elapsed));
            single[i] = elapsed[0];
            long got = populatedTotal(populateWith(scenario, records, workers, elapsed));
            parallel[i] = elapsed[0];
            if (got != want) {
                throw new IllegalStateException("concurrent population produced " + got + " records, sequential " + want);
            }
            r.digest = want;
        }
        r.phaseNanos.put("populate, 1 worker", single);
        r.phaseOps.put("populate, 1 worker", (long) records.size());
        r.phaseNanos.put("populate, " + workers + " workers", parallel);
        r.phaseOps.put("populate, " + workers + " workers", (long) records.size());
        r.counters.put("inputRecords", (long) records.size());
    }

    private static HollowWriteStateEngine populateWith(Scenario scenario, List<Scenario.Rec> records, int workers, long[] elapsed) throws Exception {
        HollowWriteStateEngine engine = new HollowWriteStateEngine();
        HollowWriteStateCreator.populateStateEngineWithTypeWriteStates(engine, scenario.schemas);
        Thread[] threads = new Thread[workers];
        Throwable[] failures = new Throwable[workers];
        long start = System.nanoTime();
        for (int w = 0; w < workers; w++) {
            int index = w;
            List<Scenario.Rec> share = records.subList(records.size() * w / workers, records.size() * (w + 1) / workers);
            threads[w] = new Thread(() -> {
                try {
                    populate(engine, share);
                } catch (Throwable t) {
                    failures[index] = t;
                }
            });
            threads[w].start();
        }
        for (Thread t : threads) {
            t.join();
        }
        elapsed[0] = System.nanoTime() - start;
        for (Throwable t : failures) {
            if (t != null) {
                throw new RuntimeException(t);
            }
        }
        return engine;
    }

    /** The number of distinct records a write state holds. */
    private static long populatedTotal(HollowWriteStateEngine engine) {
        long n = 0;
        for (com.netflix.hollow.core.write.HollowTypeWriteState state : engine.getOrderedTypeStates()) {
            n += state.getPopulatedBitSet().cardinality();
        }
        return n;
    }

    private static void populate(HollowWriteStateEngine engine, List<Scenario.Rec> records) {
        Ingest ingest = new Ingest(engine);
        for (Scenario.Rec rec : records) {
            ingest.add(rec.type, rec.data);
        }
    }
}
