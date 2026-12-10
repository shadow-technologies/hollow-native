// SPDX-License-Identifier: Apache-2.0

package com.shadow.hollow.fixtures;

import com.netflix.hollow.core.write.HollowBlobWriter;
import com.netflix.hollow.core.write.HollowWriteStateEngine;
import com.netflix.hollow.core.write.objectmapper.HollowObjectMapper;
import com.netflix.hollow.core.write.objectmapper.HollowPrimaryKey;
import com.netflix.hollow.core.write.objectmapper.HollowTypeName;
import java.io.FileOutputStream;
import java.io.OutputStream;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.Paths;

public final class GenerateLargeChain {
    private GenerateLargeChain() {}

    public static void main(String[] args) throws Exception {
        if (args.length != 1) {
            throw new IllegalArgumentException("usage: GenerateLargeChain <output-dir>");
        }
        Path output = Paths.get(args[0]);
        Files.createDirectories(output);

        HollowWriteStateEngine engine = new HollowWriteStateEngine();
        HollowObjectMapper mapper = new HollowObjectMapper(engine);
        mapper.initializeTypeState(LargeRecord.class);

        for (int i = 0; i < 96; i++) {
            mapper.add(new LargeRecord(i, "name-" + i, i * 10L, i % 2 == 0));
        }
        engine.prepareForWrite();
        HollowBlobWriter writer = new HollowBlobWriter(engine);
        write(output.resolve("snapshot-1.bin"), out -> writer.writeSnapshot(out));

        engine.prepareForNextCycle();
        for (int i = 0; i < 104; i++) {
            if (i == 7 || i == 11) {
                continue;
            }
            mapper.add(new LargeRecord(i, "name-" + i, i == 5 ? 5555L : i * 10L, i % 2 == 0));
        }
        engine.prepareForWrite();
        write(output.resolve("snapshot-2.bin"), out -> writer.writeSnapshot(out));
        write(output.resolve("delta-1-2.bin"), out -> writer.writeDelta(out));
        write(output.resolve("reverse-delta-2-1.bin"), out -> writer.writeReverseDelta(out));
    }

    private static void write(Path path, BlobWriter writer) throws Exception {
        try (OutputStream out = new FileOutputStream(path.toFile())) {
            writer.write(out);
        }
    }

    private interface BlobWriter {
        void write(OutputStream out) throws Exception;
    }

    @HollowTypeName(name = "LargeRecord")
    @HollowPrimaryKey(fields = {"id"})
    public static class LargeRecord {
        public int id;
        public String name;
        public long score;
        public boolean active;

        public LargeRecord(int id, String name, long score, boolean active) {
            this.id = id;
            this.name = name;
            this.score = score;
            this.active = active;
        }
    }
}
