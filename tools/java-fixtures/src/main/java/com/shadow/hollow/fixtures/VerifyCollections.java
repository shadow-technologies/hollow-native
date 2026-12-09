package com.shadow.hollow.fixtures;

import com.netflix.hollow.api.objects.HollowRecord;
import com.netflix.hollow.api.objects.generic.GenericHollowList;
import com.netflix.hollow.api.objects.generic.GenericHollowMap;
import com.netflix.hollow.api.objects.generic.GenericHollowObject;
import com.netflix.hollow.api.objects.generic.GenericHollowSet;
import com.netflix.hollow.core.read.HollowBlobInput;
import com.netflix.hollow.core.read.engine.HollowBlobReader;
import com.netflix.hollow.core.read.engine.HollowReadStateEngine;
import java.io.FileInputStream;
import java.util.Map;

public final class VerifyCollections {
    private VerifyCollections() {}

    public static void main(String[] args) throws Exception {
        if (args.length != 1) {
            throw new IllegalArgumentException("usage: VerifyCollections <snapshot>");
        }
        HollowReadStateEngine engine = new HollowReadStateEngine();
        try (FileInputStream fis = new FileInputStream(args[0])) {
            new HollowBlobReader(engine).readSnapshot(HollowBlobInput.serial(fis));
        }

        GenericHollowList list = new GenericHollowList(engine, "StringList", 0);
        if (list.size() != 2) {
            throw new AssertionError("StringList size expected 2 got " + list.size());
        }
        assertEquals("a", ((GenericHollowObject) list.get(0)).getString("value"), "list[0]");
        assertEquals("b", ((GenericHollowObject) list.get(1)).getString("value"), "list[1]");

        GenericHollowSet set = new GenericHollowSet(engine, "StringSet", 0);
        if (set.size() != 2) {
            throw new AssertionError("StringSet size expected 2 got " + set.size());
        }

        GenericHollowMap map = new GenericHollowMap(engine, "StringMap", 0);
        if (map.size() != 1) {
            throw new AssertionError("StringMap size expected 1 got " + map.size());
        }
        Map.Entry<HollowRecord, HollowRecord> entry = (Map.Entry<HollowRecord, HollowRecord>) map.entrySet().iterator().next();
        assertEquals("a", ((GenericHollowObject) entry.getKey()).getString("value"), "map key");
        assertEquals("b", ((GenericHollowObject) entry.getValue()).getString("value"), "map value");
    }

    private static void assertEquals(String expected, String actual, String field) {
        if (!expected.equals(actual)) {
            throw new AssertionError(field + " expected " + expected + " got " + actual);
        }
    }
}
