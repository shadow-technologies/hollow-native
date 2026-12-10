// SPDX-License-Identifier: Apache-2.0

package com.shadow.hollow.parity;

import com.netflix.hollow.core.HollowDataset;
import com.netflix.hollow.core.schema.HollowListSchema;
import com.netflix.hollow.core.schema.HollowMapSchema;
import com.netflix.hollow.core.schema.HollowObjectSchema;
import com.netflix.hollow.core.schema.HollowSchema;
import com.netflix.hollow.core.schema.HollowSetSchema;
import com.netflix.hollow.core.write.HollowListWriteRecord;
import com.netflix.hollow.core.write.HollowMapWriteRecord;
import com.netflix.hollow.core.write.HollowObjectWriteRecord;
import com.netflix.hollow.core.write.HollowSetWriteRecord;
import com.netflix.hollow.core.write.HollowWriteRecord;
import com.netflix.hollow.core.write.HollowWriteStateEngine;
import java.util.ArrayDeque;
import java.util.HashMap;
import java.util.List;
import java.util.Map;

/**
 * Adds scenario records (schema-typed JSON values, see parity/README.md) to a
 * {@link HollowWriteStateEngine}, children first, the way HollowObjectMapper would.
 */
final class Ingest {
    /** Where finished write records go: a write state engine, or a flat record under construction. */
    interface Sink {
        int add(HollowSchema schema, HollowWriteRecord rec);
    }

    private final HollowDataset dataset;
    private final Sink sink;
    private final Map<String, ArrayDeque<HollowObjectWriteRecord>> objectRecs = new HashMap<>();
    private final ArrayDeque<HollowListWriteRecord> listRecs = new ArrayDeque<>();
    private final ArrayDeque<HollowSetWriteRecord> setRecs = new ArrayDeque<>();
    private final ArrayDeque<HollowMapWriteRecord> mapRecs = new ArrayDeque<>();

    Ingest(HollowWriteStateEngine engine) {
        this(engine, (schema, rec) -> engine.add(schema.getName(), rec));
    }

    Ingest(HollowDataset dataset, Sink sink) {
        this.dataset = dataset;
        this.sink = sink;
    }

    /** Adds one record of {@code type} and returns its ordinal. */
    int add(String type, Object value) {
        HollowSchema schema = dataset.getSchema(type);
        if (schema == null) {
            throw new IllegalArgumentException("unknown type " + type);
        }
        switch (schema.getSchemaType()) {
            case OBJECT:
                return addObject((HollowObjectSchema) schema, Json.object(value));
            case LIST:
                return addList((HollowListSchema) schema, Json.array(value));
            case SET:
                return addSet((HollowSetSchema) schema, Json.array(value));
            case MAP:
                return addMap((HollowMapSchema) schema, Json.array(value));
            default:
                throw new IllegalArgumentException("unsupported schema type " + schema.getSchemaType());
        }
    }

    private int addObject(HollowObjectSchema schema, Map<String, Object> value) {
        ArrayDeque<HollowObjectWriteRecord> pool = objectRecs.computeIfAbsent(schema.getName(), k -> new ArrayDeque<>());
        HollowObjectWriteRecord rec = pool.isEmpty() ? new HollowObjectWriteRecord(schema) : pool.pop();
        rec.reset();
        for (int i = 0; i < schema.numFields(); i++) {
            String name = schema.getFieldName(i);
            Object v = value.get(name);
            if (v == null) {
                continue;
            }
            switch (schema.getFieldType(i)) {
                case INT:
                    rec.setInt(name, (int) ((Json.Num) v).asLong());
                    break;
                case LONG:
                    rec.setLong(name, ((Json.Num) v).asLong());
                    break;
                case FLOAT:
                    rec.setFloat(name, Float.parseFloat(v.toString()));
                    break;
                case DOUBLE:
                    rec.setDouble(name, Double.parseDouble(v.toString()));
                    break;
                case BOOLEAN:
                    rec.setBoolean(name, (Boolean) v);
                    break;
                case STRING:
                    rec.setString(name, (String) v);
                    break;
                case BYTES:
                    rec.setBytes(name, unhex((String) v));
                    break;
                case REFERENCE:
                    rec.setReference(name, add(schema.getReferencedType(i), v));
                    break;
                default:
                    throw new IllegalArgumentException("unsupported field type " + schema.getFieldType(i));
            }
        }
        int ordinal = sink.add(schema, rec);
        pool.push(rec);
        return ordinal;
    }

    private int addList(HollowListSchema schema, List<Object> value) {
        HollowListWriteRecord rec = listRecs.isEmpty() ? new HollowListWriteRecord() : listRecs.pop();
        rec.reset();
        for (Object element : value) {
            rec.addElement(add(schema.getElementType(), element));
        }
        int ordinal = sink.add(schema, rec);
        listRecs.push(rec);
        return ordinal;
    }

    private int addSet(HollowSetSchema schema, List<Object> value) {
        HollowSetWriteRecord rec = setRecs.isEmpty() ? new HollowSetWriteRecord() : setRecs.pop();
        rec.reset();
        for (Object element : value) {
            rec.addElement(add(schema.getElementType(), element));
        }
        int ordinal = sink.add(schema, rec);
        setRecs.push(rec);
        return ordinal;
    }

    private int addMap(HollowMapSchema schema, List<Object> value) {
        HollowMapWriteRecord rec = mapRecs.isEmpty() ? new HollowMapWriteRecord() : mapRecs.pop();
        rec.reset();
        for (Object entry : value) {
            List<Object> kv = Json.array(entry);
            int key = add(schema.getKeyType(), kv.get(0));
            int val = add(schema.getValueType(), kv.get(1));
            rec.addEntry(key, val);
        }
        int ordinal = sink.add(schema, rec);
        mapRecs.push(rec);
        return ordinal;
    }

    static byte[] unhex(String hex) {
        byte[] out = new byte[hex.length() / 2];
        for (int i = 0; i < out.length; i++) {
            out[i] = (byte) Integer.parseInt(hex.substring(2 * i, 2 * i + 2), 16);
        }
        return out;
    }
}
