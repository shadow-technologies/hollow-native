package com.shadow.hollow.fixtures;

import com.netflix.hollow.api.objects.generic.GenericHollowObject;
import com.netflix.hollow.core.read.HollowBlobInput;
import com.netflix.hollow.core.read.engine.HollowBlobReader;
import com.netflix.hollow.core.read.engine.HollowReadStateEngine;
import com.netflix.hollow.core.read.engine.HollowTypeReadState;
import com.netflix.hollow.core.read.engine.PopulatedOrdinalListener;
import java.io.FileInputStream;
import java.util.BitSet;

public final class VerifyShardedReverseDelta {
    private VerifyShardedReverseDelta() {}

    public static void main(String[] args) throws Exception {
        if (args.length != 3) {
            throw new IllegalArgumentException("usage: VerifyShardedReverseDelta <snapshot> <delta> <reverse-delta>");
        }
        HollowReadStateEngine engine = new HollowReadStateEngine();
        HollowBlobReader reader = new HollowBlobReader(engine);
        try (FileInputStream fis = new FileInputStream(args[0])) {
            reader.readSnapshot(HollowBlobInput.serial(fis));
        }
        try (FileInputStream fis = new FileInputStream(args[1])) {
            reader.applyDelta(HollowBlobInput.serial(fis));
        }
        try (FileInputStream fis = new FileInputStream(args[2])) {
            reader.applyDelta(HollowBlobInput.serial(fis));
        }
        GenericHollowObject movie = new GenericHollowObject(engine, "Movie", 0);
        assertEquals(1L, movie.getLong("id"), "Movie[0].id");
        HollowTypeReadState typeState = engine.getTypeState("Movie");
        BitSet populated = typeState.getListener(PopulatedOrdinalListener.class).getPopulatedOrdinals();
        if (populated.get(12)) {
            throw new AssertionError("Movie ordinal 12 should be removed after reverse delta");
        }
    }

    private static void assertEquals(long expected, long actual, String field) {
        if (expected != actual) {
            throw new AssertionError(field + " expected " + expected + " got " + actual);
        }
    }
}
