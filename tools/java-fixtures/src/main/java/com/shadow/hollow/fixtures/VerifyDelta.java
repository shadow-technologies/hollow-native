package com.shadow.hollow.fixtures;

import com.netflix.hollow.api.objects.generic.GenericHollowObject;
import com.netflix.hollow.core.read.HollowBlobInput;
import com.netflix.hollow.core.read.engine.HollowBlobReader;
import com.netflix.hollow.core.read.engine.HollowReadStateEngine;
import java.io.FileInputStream;

public final class VerifyDelta {
    private VerifyDelta() {}

    public static void main(String[] args) throws Exception {
        if (args.length != 2) {
            throw new IllegalArgumentException("usage: VerifyDelta <snapshot> <delta>");
        }
        HollowReadStateEngine engine = new HollowReadStateEngine();
        HollowBlobReader reader = new HollowBlobReader(engine);
        try (FileInputStream fis = new FileInputStream(args[0])) {
            reader.readSnapshot(HollowBlobInput.serial(fis));
        }
        try (FileInputStream fis = new FileInputStream(args[1])) {
            reader.applyDelta(HollowBlobInput.serial(fis));
        }

        GenericHollowObject movie = new GenericHollowObject(engine, "Movie", 1);
        assertEquals(8L, movie.getLong("id"), "Movie[1].id");
        assertEquals(84, movie.getInt("rating"), "Movie[1].rating");
        int titleOrdinal = movie.getOrdinal("title");
        GenericHollowObject title = new GenericHollowObject(engine, "String", titleOrdinal);
        assertEquals("Delta title", title.getString("value"), "String[1].value");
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
}
