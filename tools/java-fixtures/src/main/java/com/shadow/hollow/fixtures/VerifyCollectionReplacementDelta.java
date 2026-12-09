package com.shadow.hollow.fixtures;

import com.netflix.hollow.api.objects.generic.GenericHollowList;
import com.netflix.hollow.api.objects.generic.GenericHollowMap;
import com.netflix.hollow.api.objects.generic.GenericHollowObject;
import com.netflix.hollow.api.objects.generic.GenericHollowSet;
import com.netflix.hollow.core.read.HollowBlobInput;
import com.netflix.hollow.core.read.engine.HollowBlobReader;
import com.netflix.hollow.core.read.engine.HollowReadStateEngine;
import java.io.FileInputStream;
import java.util.HashSet;
import java.util.Map;
import java.util.Set;

public final class VerifyCollectionReplacementDelta {
    private VerifyCollectionReplacementDelta() {}

    public static void main(String[] args) throws Exception {
        if (args.length != 2) {
            throw new IllegalArgumentException("usage: VerifyCollectionReplacementDelta <snapshot> <delta>");
        }
        HollowReadStateEngine engine = new HollowReadStateEngine();
        HollowBlobReader reader = new HollowBlobReader(engine);
        try (FileInputStream fis = new FileInputStream(args[0])) {
            reader.readSnapshot(HollowBlobInput.serial(fis));
        }
        try (FileInputStream fis = new FileInputStream(args[1])) {
            reader.applyDelta(HollowBlobInput.serial(fis));
        }

        GenericHollowObject catalog = new GenericHollowObject(engine, "Catalog", 0);
        if (catalog.getLong("id") != 1L) {
            throw new AssertionError("Catalog[0].id expected 1 got " + catalog.getLong("id"));
        }

        int listOrdinal = catalog.getOrdinal("titles");
        GenericHollowList list = new GenericHollowList(engine, "StringList", listOrdinal);
        if (list.size() != 2) {
            throw new AssertionError("Catalog[0].titles size expected 2 got " + list.size());
        }
        assertEquals("a", ((GenericHollowObject) list.get(0)).getString("value"), "titles[0]");
        assertEquals("c", ((GenericHollowObject) list.get(1)).getString("value"), "titles[1]");

        int setOrdinal = catalog.getOrdinal("tags");
        GenericHollowSet set = new GenericHollowSet(engine, "StringSet", setOrdinal);
        Set<String> setValues = new HashSet<>();
        for (GenericHollowObject value : set.objects()) {
            setValues.add(value.getString("value"));
        }
        if (!setValues.equals(Set.of("a", "c"))) {
            throw new AssertionError("Catalog[0].tags expected [a, c] got " + setValues);
        }

        int mapOrdinal = catalog.getOrdinal("attrs");
        GenericHollowMap map = new GenericHollowMap(engine, "StringMap", mapOrdinal);
        int mapEntries = 0;
        for (Map.Entry<?, ?> entry : map.entries()) {
            GenericHollowObject key = (GenericHollowObject) entry.getKey();
            GenericHollowObject value = (GenericHollowObject) entry.getValue();
            assertEquals("a", key.getString("value"), "attrs key");
            assertEquals("c", value.getString("value"), "attrs value");
            mapEntries++;
        }
        if (mapEntries != 1) {
            throw new AssertionError("Catalog[0].attrs size expected 1 got " + mapEntries);
        }
    }

    private static void assertEquals(String expected, String actual, String field) {
        if (!expected.equals(actual)) {
            throw new AssertionError(field + " expected " + expected + " got " + actual);
        }
    }
}
