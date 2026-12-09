package com.shadow.hollow.fixtures;

import com.netflix.hollow.api.objects.generic.GenericHollowObject;
import com.netflix.hollow.core.read.HollowBlobInput;
import com.netflix.hollow.core.read.engine.HollowBlobReader;
import com.netflix.hollow.core.read.engine.HollowReadStateEngine;
import com.netflix.hollow.core.read.engine.HollowTypeReadState;
import com.netflix.hollow.core.read.engine.PopulatedOrdinalListener;
import java.io.FileInputStream;
import java.util.BitSet;

public final class VerifyMutationDelta {
    private VerifyMutationDelta() {}

    public static void main(String[] args) throws Exception {
        if (args.length != 2) {
            throw new IllegalArgumentException("usage: VerifyMutationDelta <snapshot> <delta>");
        }
        HollowReadStateEngine engine = new HollowReadStateEngine();
        HollowBlobReader reader = new HollowBlobReader(engine);
        try (FileInputStream fis = new FileInputStream(args[0])) {
            reader.readSnapshot(HollowBlobInput.serial(fis));
        }
        try (FileInputStream fis = new FileInputStream(args[1])) {
            reader.applyDelta(HollowBlobInput.serial(fis));
        }

        GenericHollowObject movie = new GenericHollowObject(engine, "Movie", 0);
        assertEquals(70L, movie.getLong("id"), "Movie[0].id");
        assertEquals(420, movie.getInt("rating"), "Movie[0].rating");
        HollowTypeReadState typeState = engine.getTypeState("Movie");
        BitSet populated = typeState.getListener(PopulatedOrdinalListener.class).getPopulatedOrdinals();
        if (populated.get(1)) {
            throw new AssertionError("Movie ordinal 1 should be removed");
        }
    }

    private static void assertEquals(long expected, long actual, String field) {
        if (expected != actual) {
            throw new AssertionError(field + " expected " + expected + " got " + actual);
        }
    }
}
