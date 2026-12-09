package com.shadow.hollow.fixtures;

import com.netflix.hollow.api.objects.generic.GenericHollowList;
import com.netflix.hollow.api.objects.generic.GenericHollowObject;
import com.netflix.hollow.core.read.HollowBlobInput;
import com.netflix.hollow.core.read.engine.HollowBlobReader;
import com.netflix.hollow.core.read.engine.HollowReadStateEngine;
import java.io.FileInputStream;

public final class VerifyListDelta {
    private VerifyListDelta() {}

    public static void main(String[] args) throws Exception {
        if (args.length != 2) {
            throw new IllegalArgumentException("usage: VerifyListDelta <snapshot> <delta>");
        }
        HollowReadStateEngine engine = new HollowReadStateEngine();
        HollowBlobReader reader = new HollowBlobReader(engine);
        try (FileInputStream fis = new FileInputStream(args[0])) {
            reader.readSnapshot(HollowBlobInput.serial(fis));
        }
        try (FileInputStream fis = new FileInputStream(args[1])) {
            reader.applyDelta(HollowBlobInput.serial(fis));
        }
        GenericHollowList list = new GenericHollowList(engine, "StringList", 1);
        if (list.size() != 2) {
            throw new AssertionError("StringList size expected 2 got " + list.size());
        }
        assertEquals("a", ((GenericHollowObject) list.get(0)).getString("value"), "list[0]");
        assertEquals("c", ((GenericHollowObject) list.get(1)).getString("value"), "list[1]");
    }

    private static void assertEquals(String expected, String actual, String field) {
        if (!expected.equals(actual)) {
            throw new AssertionError(field + " expected " + expected + " got " + actual);
        }
    }
}
