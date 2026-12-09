package com.shadow.hollow.fixtures;

import com.netflix.hollow.api.objects.generic.GenericHollowMap;
import com.netflix.hollow.api.objects.generic.GenericHollowSet;
import com.netflix.hollow.core.read.HollowBlobInput;
import com.netflix.hollow.core.read.engine.HollowBlobReader;
import com.netflix.hollow.core.read.engine.HollowReadStateEngine;
import java.io.FileInputStream;

public final class VerifySetMapDelta {
    private VerifySetMapDelta() {}

    public static void main(String[] args) throws Exception {
        if (args.length != 2) {
            throw new IllegalArgumentException("usage: VerifySetMapDelta <snapshot> <delta>");
        }
        HollowReadStateEngine engine = new HollowReadStateEngine();
        HollowBlobReader reader = new HollowBlobReader(engine);
        try (FileInputStream fis = new FileInputStream(args[0])) {
            reader.readSnapshot(HollowBlobInput.serial(fis));
        }
        try (FileInputStream fis = new FileInputStream(args[1])) {
            reader.applyDelta(HollowBlobInput.serial(fis));
        }
        GenericHollowSet set = new GenericHollowSet(engine, "StringSet", 1);
        if (set.size() != 2) {
            throw new AssertionError("StringSet ordinal 1 size expected 2 got " + set.size());
        }
        GenericHollowMap map = new GenericHollowMap(engine, "StringMap", 1);
        if (map.size() != 1) {
            throw new AssertionError("StringMap ordinal 1 size expected 1 got " + map.size());
        }
    }
}
