package com.shadow.hollow.fixtures;

import com.netflix.hollow.core.memory.encoding.HashCodes;
import com.netflix.hollow.core.write.HollowBlobWriter;
import com.netflix.hollow.core.write.HollowWriteStateEngine;
import com.netflix.hollow.core.write.objectmapper.HollowObjectMapper;
import com.netflix.hollow.core.write.objectmapper.HollowPrimaryKey;
import com.netflix.hollow.core.write.objectmapper.HollowTypeName;
import com.netflix.hollow.core.schema.HollowListSchema;
import com.netflix.hollow.core.schema.HollowMapSchema;
import com.netflix.hollow.core.schema.HollowObjectSchema;
import com.netflix.hollow.core.schema.HollowObjectSchema.FieldType;
import com.netflix.hollow.core.schema.HollowSchema;
import com.netflix.hollow.core.schema.HollowSetSchema;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.OutputStream;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.Paths;
import java.util.Arrays;
import java.util.LinkedHashMap;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;

public final class HollowFixtureGenerator {
    private HollowFixtureGenerator() {}

    public static void main(String[] args) throws Exception {
        Path output = Paths.get(args.length == 0 ? "go/testdata/java-fixtures" : args[0]);
        Files.createDirectories(output.resolve("schemas"));
        Files.createDirectories(output.resolve("blobs"));

        List<HollowSchema> schemas = Arrays.asList(movieSchema(),
                new HollowListSchema("MovieList", "Movie"),
                new HollowSetSchema("MovieSet", "Movie", "id"),
                new HollowMapSchema("MovieMap", "String", "Movie", "id"));

        StringBuilder manifest = new StringBuilder();
        manifest.append("{\n");
        manifest.append("  \"generator\": \"HollowFixtureGenerator\",\n");
        manifest.append("  \"fixtures\": [\n");
        for (int i = 0; i < schemas.size(); i++) {
            HollowSchema schema = schemas.get(i);
            String fileName = schema.getName() + ".schema.bin";
            writeSchema(output.resolve("schemas").resolve(fileName), schema);
            manifest.append("    {\"type\": \"schema\", \"name\": \"")
                    .append(schema.getName())
                    .append("\", \"file\": \"schemas/")
                    .append(fileName)
                    .append("\"}");
            manifest.append(",\n");
        }
        writeBlobFixtures(output, manifest);
        writeHashFixtures(output);
        manifest.append("  ]\n");
        manifest.append("}\n");
        Files.write(output.resolve("manifest.json"), manifest.toString().getBytes(StandardCharsets.UTF_8));
    }

    private static HollowObjectSchema movieSchema() {
        HollowObjectSchema schema = new HollowObjectSchema("Movie", 4, "id");
        schema.addField("id", FieldType.LONG);
        schema.addField("title", FieldType.STRING);
        schema.addField("rating", FieldType.INT);
        schema.addField("director", FieldType.REFERENCE, "Person");
        return schema;
    }

    private static void writeSchema(Path path, HollowSchema schema) throws IOException {
        try (OutputStream out = new FileOutputStream(path.toFile())) {
            schema.writeTo(out);
        }
    }

    private static void writeBlobFixtures(Path output, StringBuilder manifest) throws IOException {
        HollowWriteStateEngine engine = new HollowWriteStateEngine();
        HollowObjectMapper mapper = new HollowObjectMapper(engine);
        mapper.initializeTypeState(MovieRecord.class);
        mapper.initializeTypeState(CollectionRecord.class);

        mapper.add(new MovieRecord(1L, "First", 100));
        mapper.add(new MovieRecord(2L, "Second", 200));
        mapper.add(new CollectionRecord(1L,
                Arrays.asList("alpha", "beta"),
                new LinkedHashSet<String>(Arrays.asList("red", "blue")),
                linkedMap("k1", "v1", "k2", "v2")));
        engine.prepareForWrite();

        HollowBlobWriter writer = new HollowBlobWriter(engine);
        writeBlob(output.resolve("blobs/snapshot-1.bin"), out -> writer.writeSnapshot(out));

        engine.prepareForNextCycle();
        mapper.add(new MovieRecord(1L, "First", 101));
        mapper.add(new MovieRecord(3L, "Third", 300));
        mapper.add(new CollectionRecord(1L,
                Arrays.asList("alpha", "gamma"),
                new LinkedHashSet<String>(Arrays.asList("red", "green")),
                linkedMap("k1", "v1b", "k3", "v3")));
        engine.prepareForWrite();

        writeBlob(output.resolve("blobs/snapshot-2.bin"), out -> writer.writeSnapshot(out));
        writeBlob(output.resolve("blobs/delta-1-2.bin"), out -> writer.writeDelta(out));
        writeBlob(output.resolve("blobs/reverse-delta-2-1.bin"), out -> writer.writeReverseDelta(out));

        manifest.append("    {\"type\": \"snapshot\", \"version\": 1, \"file\": \"blobs/snapshot-1.bin\"},\n");
        manifest.append("    {\"type\": \"snapshot\", \"version\": 2, \"file\": \"blobs/snapshot-2.bin\"},\n");
        manifest.append("    {\"type\": \"delta\", \"from\": 1, \"to\": 2, \"file\": \"blobs/delta-1-2.bin\"},\n");
        manifest.append("    {\"type\": \"reverse-delta\", \"from\": 2, \"to\": 1, \"file\": \"blobs/reverse-delta-2-1.bin\"}\n");
    }

    private static void writeBlob(Path path, BlobWriter writer) throws IOException {
        try (OutputStream out = new FileOutputStream(path.toFile())) {
            writer.write(out);
        }
    }

    private static void writeHashFixtures(Path output) throws IOException {
        StringBuilder hashes = new StringBuilder();
        hashes.append("HashBytes(Movie)=").append(HashCodes.hashCode("Movie".getBytes(StandardCharsets.UTF_8))).append("\n");
        hashes.append("HashString(Movie)=").append(HashCodes.hashCode("Movie")).append("\n");
        hashes.append("HashString(e-acute)=").append(HashCodes.hashCode("é")).append("\n");
        hashes.append("HashInt(12345)=").append(HashCodes.hashInt(12345)).append("\n");
        hashes.append("HashLong(1234567890123)=").append(HashCodes.hashLong(1234567890123L)).append("\n");
        hashes.append("HashTableSize(0)=").append(HashCodes.hashTableSize(0)).append("\n");
        hashes.append("HashTableSize(3)=").append(HashCodes.hashTableSize(3)).append("\n");
        hashes.append("HashTableSize(100)=").append(HashCodes.hashTableSize(100)).append("\n");
        Files.write(output.resolve("hashes.txt"), hashes.toString().getBytes(StandardCharsets.UTF_8));
    }

    private static Map<String, String> linkedMap(String... values) {
        LinkedHashMap<String, String> map = new LinkedHashMap<String, String>();
        for (int i = 0; i < values.length; i += 2) {
            map.put(values[i], values[i + 1]);
        }
        return map;
    }

    private interface BlobWriter {
        void write(OutputStream out) throws IOException;
    }

    @HollowTypeName(name = "MovieRecord")
    @HollowPrimaryKey(fields = {"id"})
    public static class MovieRecord {
        public long id;
        public String title;
        public int rating;

        public MovieRecord(long id, String title, int rating) {
            this.id = id;
            this.title = title;
            this.rating = rating;
        }
    }

    @HollowTypeName(name = "CollectionRecord")
    @HollowPrimaryKey(fields = {"id"})
    public static class CollectionRecord {
        public long id;
        public List<String> names;
        public Set<String> tags;
        public Map<String, String> attributes;

        public CollectionRecord(long id, List<String> names, Set<String> tags, Map<String, String> attributes) {
            this.id = id;
            this.names = names;
            this.tags = tags;
            this.attributes = attributes;
        }
    }
}
