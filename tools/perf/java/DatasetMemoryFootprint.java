import com.netflix.hollow.core.read.HollowBlobInput;
import com.netflix.hollow.core.read.engine.HollowBlobReader;
import com.netflix.hollow.core.read.engine.HollowReadStateEngine;
import com.netflix.hollow.core.schema.HollowObjectSchema;
import com.netflix.hollow.core.write.HollowBlobWriter;
import com.netflix.hollow.core.write.HollowObjectTypeWriteState;
import com.netflix.hollow.core.write.HollowObjectWriteRecord;
import com.netflix.hollow.core.write.HollowWriteStateEngine;
import java.io.BufferedReader;
import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Paths;
import java.time.Instant;

public final class DatasetMemoryFootprint {
    private static volatile HollowReadStateEngine SINK;

    private DatasetMemoryFootprint() {
    }

    public static void main(String[] args) throws Exception {
        int records = parseRecords(args);

        HollowWriteStateEngine writeEngine = new HollowWriteStateEngine();
        HollowObjectSchema schema = new HollowObjectSchema("TestObject", 2);
        schema.addField("f1", HollowObjectSchema.FieldType.INT);
        schema.addField("f2", HollowObjectSchema.FieldType.STRING);
        HollowObjectTypeWriteState typeWriteState = new HollowObjectTypeWriteState(schema);
        writeEngine.addTypeState(typeWriteState);
        for (int i = 0; i < records; i++) {
            addRecord(writeEngine, schema, i);
        }

        byte[] snapshot = writeSnapshot(writeEngine);
        writeEngine = null;
        typeWriteState = null;

        forceGc();
        long baselineHeap = heapUsedBytes();
        long baselineRss = rssBytes();

        HollowReadStateEngine readEngine = new HollowReadStateEngine();
        HollowBlobReader reader = new HollowBlobReader(readEngine);
        reader.readSnapshot(HollowBlobInput.serial(snapshot));
        SINK = readEngine;

        forceGc();
        long loadedHeap = heapUsedBytes();
        long loadedRss = rssBytes();

        long heapDelta = loadedHeap - baselineHeap;
        long rssDelta = deltaRss(baselineRss, loadedRss);

        StringBuilder out = new StringBuilder(512);
        out.append("{\n");
        out.append("  \"runtime\": \"java\",\n");
        out.append("  \"java_version\": \"").append(escape(System.getProperty("java.version"))).append("\",\n");
        out.append("  \"records\": ").append(records).append(",\n");
        out.append("  \"snapshot_bytes\": ").append(snapshot.length).append(",\n");
        out.append("  \"baseline_heap_bytes\": ").append(baselineHeap).append(",\n");
        out.append("  \"loaded_heap_bytes\": ").append(loadedHeap).append(",\n");
        out.append("  \"heap_delta_bytes\": ").append(heapDelta).append(",\n");
        out.append("  \"baseline_rss_bytes\": ").append(baselineRss).append(",\n");
        out.append("  \"loaded_rss_bytes\": ").append(loadedRss).append(",\n");
        out.append("  \"rss_delta_bytes\": ").append(rssDelta).append(",\n");
        out.append("  \"measurement_timestamp_utc\": \"").append(escape(Instant.now().toString())).append("\"\n");
        out.append("}\n");
        System.out.print(out.toString());
    }

    private static int parseRecords(String[] args) {
        int records = 1_000_000;
        for (int i = 0; i < args.length; i++) {
            String arg = args[i];
            if (arg.startsWith("--records=")) {
                records = Integer.parseInt(arg.substring("--records=".length()));
                continue;
            }
            if ("--records".equals(arg) && i + 1 < args.length) {
                records = Integer.parseInt(args[++i]);
            }
        }
        if (records <= 0) {
            throw new IllegalArgumentException("records must be > 0");
        }
        return records;
    }

    private static void addRecord(HollowWriteStateEngine writeEngine, HollowObjectSchema schema, int ordinal) {
        HollowObjectWriteRecord rec = new HollowObjectWriteRecord(schema);
        rec.setInt("f1", 1);
        rec.setString("f2", Integer.toString(ordinal));
        writeEngine.add("TestObject", rec);
    }

    private static byte[] writeSnapshot(HollowWriteStateEngine writeEngine) throws IOException {
        ByteArrayOutputStream baos = new ByteArrayOutputStream();
        HollowBlobWriter writer = new HollowBlobWriter(writeEngine);
        writer.writeSnapshot(baos);
        return baos.toByteArray();
    }

    private static void forceGc() throws InterruptedException {
        for (int i = 0; i < 4; i++) {
            System.gc();
            System.runFinalization();
            Thread.sleep(50L);
        }
    }

    private static long heapUsedBytes() {
        Runtime runtime = Runtime.getRuntime();
        return runtime.totalMemory() - runtime.freeMemory();
    }

    private static long rssBytes() {
        try (BufferedReader reader = Files.newBufferedReader(Paths.get("/proc/self/status"), StandardCharsets.UTF_8)) {
            String line;
            while ((line = reader.readLine()) != null) {
                if (!line.startsWith("VmRSS:")) {
                    continue;
                }
                String[] parts = line.trim().split("\\s+");
                if (parts.length < 2) {
                    return -1L;
                }
                long kb = Long.parseLong(parts[1]);
                return kb * 1024L;
            }
        } catch (IOException | NumberFormatException e) {
            return -1L;
        }
        return -1L;
    }

    private static long deltaRss(long before, long after) {
        if (before < 0L || after < 0L) {
            return -1L;
        }
        return after - before;
    }

    private static String escape(String value) {
        return value.replace("\\", "\\\\").replace("\"", "\\\"");
    }
}
