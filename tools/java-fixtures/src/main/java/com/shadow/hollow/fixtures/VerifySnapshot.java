package com.shadow.hollow.fixtures;

import com.netflix.hollow.api.objects.generic.GenericHollowObject;
import com.netflix.hollow.core.read.HollowBlobInput;
import com.netflix.hollow.core.read.engine.HollowBlobReader;
import com.netflix.hollow.core.read.engine.HollowReadStateEngine;
import java.io.FileInputStream;

public final class VerifySnapshot {
    private VerifySnapshot() {}

    public static void main(String[] args) throws Exception {
        if (args.length != 1) {
            throw new IllegalArgumentException("usage: VerifySnapshot <snapshot>");
        }
        HollowReadStateEngine engine = new HollowReadStateEngine();
        try (FileInputStream fis = new FileInputStream(args[0])) {
            new HollowBlobReader(engine).readSnapshot(HollowBlobInput.serial(fis));
        }

        GenericHollowObject movie = new GenericHollowObject(engine, "Movie", 0);
        assertEquals(7L, movie.getLong("id"), "Movie.id");
        assertEquals(42, movie.getInt("rating"), "Movie.rating");
        assertEquals(1.5f, movie.getFloat("score"), "Movie.score");
        assertEquals(2.25d, movie.getDouble("rank"), "Movie.rank");
        if (!movie.getBoolean("active")) {
            throw new AssertionError("Movie.active expected true");
        }

        int titleOrdinal = movie.getOrdinal("title");
        GenericHollowObject title = new GenericHollowObject(engine, "String", titleOrdinal);
        assertEquals("Go title", title.getString("value"), "String.value");
    }

    private static void assertEquals(long expected, long actual, String field) {
        if (expected != actual) {
            throw new AssertionError(field + " expected " + expected + " got " + actual);
        }
    }

    private static void assertEquals(String expected, String actual, String field) {
        if (!expected.equals(actual)) {
            throw new AssertionError(field + " expected " + expected + " got " + actual);
        }
    }

    private static void assertEquals(float expected, float actual, String field) {
        if (Float.compare(expected, actual) != 0) {
            throw new AssertionError(field + " expected " + expected + " got " + actual);
        }
    }

    private static void assertEquals(double expected, double actual, String field) {
        if (Double.compare(expected, actual) != 0) {
            throw new AssertionError(field + " expected " + expected + " got " + actual);
        }
    }
}
