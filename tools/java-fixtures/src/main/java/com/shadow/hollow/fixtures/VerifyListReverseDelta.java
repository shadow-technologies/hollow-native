package com.shadow.hollow.fixtures;

import com.netflix.hollow.api.objects.generic.GenericHollowList;
import com.netflix.hollow.core.read.HollowBlobInput;
import com.netflix.hollow.core.read.engine.HollowBlobReader;
import com.netflix.hollow.core.read.engine.HollowReadStateEngine;
import com.netflix.hollow.core.read.engine.HollowTypeReadState;
import com.netflix.hollow.core.read.engine.PopulatedOrdinalListener;
import java.io.FileInputStream;
import java.util.BitSet;

public final class VerifyListReverseDelta {
    private VerifyListReverseDelta() {}

    public static void main(String[] args) throws Exception {
        if (args.length != 3) {
            throw new IllegalArgumentException("usage: VerifyListReverseDelta <snapshot> <delta> <reverse-delta>");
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
        GenericHollowList list = new GenericHollowList(engine, "StringList", 0);
        if (list.size() != 2) {
            throw new AssertionError("StringList ordinal 0 size expected 2 got " + list.size());
        }
        HollowTypeReadState typeState = engine.getTypeState("StringList");
        BitSet populated = typeState.getListener(PopulatedOrdinalListener.class).getPopulatedOrdinals();
        if (populated.get(1)) {
            throw new AssertionError("StringList ordinal 1 should be removed after reverse delta");
        }
    }
}
