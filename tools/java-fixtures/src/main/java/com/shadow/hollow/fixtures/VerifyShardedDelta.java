package com.shadow.hollow.fixtures;

import com.netflix.hollow.api.objects.generic.GenericHollowObject;
import com.netflix.hollow.core.read.HollowBlobInput;
import com.netflix.hollow.core.read.engine.HollowBlobReader;
import com.netflix.hollow.core.read.engine.HollowReadStateEngine;
import java.io.FileInputStream;

public final class VerifyShardedDelta {
    private VerifyShardedDelta() {}

    public static void main(String[] args) throws Exception {
        if (args.length != 2) {
            throw new IllegalArgumentException("usage: VerifyShardedDelta <snapshot> <delta>");
        }
        HollowReadStateEngine engine = new HollowReadStateEngine();
        HollowBlobReader reader = new HollowBlobReader(engine);
        try (FileInputStream fis = new FileInputStream(args[0])) {
            reader.readSnapshot(HollowBlobInput.serial(fis));
        }
        try (FileInputStream fis = new FileInputStream(args[1])) {
            reader.applyDelta(HollowBlobInput.serial(fis));
        }
        GenericHollowObject movie = new GenericHollowObject(engine, "Movie", 12);
        assertEquals(100L, movie.getLong("id"), "Movie[12].id");
        assertEquals(500, movie.getInt("rating"), "Movie[12].rating");
    }

    private static void assertEquals(long expected, long actual, String field) {
        if (expected != actual) {
            throw new AssertionError(field + " expected " + expected + " got " + actual);
        }
    }
}
