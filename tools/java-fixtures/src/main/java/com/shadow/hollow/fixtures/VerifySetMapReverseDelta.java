package com.shadow.hollow.fixtures;

import com.netflix.hollow.api.objects.generic.GenericHollowMap;
import com.netflix.hollow.api.objects.generic.GenericHollowSet;
import com.netflix.hollow.core.read.HollowBlobInput;
import com.netflix.hollow.core.read.engine.HollowBlobReader;
import com.netflix.hollow.core.read.engine.HollowReadStateEngine;
import com.netflix.hollow.core.read.engine.HollowTypeReadState;
import com.netflix.hollow.core.read.engine.PopulatedOrdinalListener;
import java.io.FileInputStream;
import java.util.BitSet;

public final class VerifySetMapReverseDelta {
    private VerifySetMapReverseDelta() {}

    public static void main(String[] args) throws Exception {
        if (args.length != 3) {
            throw new IllegalArgumentException("usage: VerifySetMapReverseDelta <snapshot> <delta> <reverse-delta>");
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
        GenericHollowSet set = new GenericHollowSet(engine, "StringSet", 0);
        if (set.size() != 2) {
            throw new AssertionError("StringSet ordinal 0 size expected 2 got " + set.size());
        }
        GenericHollowMap map = new GenericHollowMap(engine, "StringMap", 0);
        if (map.size() != 1) {
            throw new AssertionError("StringMap ordinal 0 size expected 1 got " + map.size());
        }
        assertUnpopulated(engine, "StringSet", 1);
        assertUnpopulated(engine, "StringMap", 1);
    }

    private static void assertUnpopulated(HollowReadStateEngine engine, String type, int ordinal) {
        HollowTypeReadState typeState = engine.getTypeState(type);
        BitSet populated = typeState.getListener(PopulatedOrdinalListener.class).getPopulatedOrdinals();
        if (populated.get(ordinal)) {
            throw new AssertionError(type + " ordinal " + ordinal + " should be removed");
        }
    }
}
