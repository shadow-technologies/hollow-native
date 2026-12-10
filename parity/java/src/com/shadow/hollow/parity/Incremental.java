// SPDX-License-Identifier: Apache-2.0

package com.shadow.hollow.parity;

import com.netflix.hollow.api.producer.HollowProducer;
import com.netflix.hollow.core.HollowDataset;
import com.netflix.hollow.core.index.key.PrimaryKey;
import com.netflix.hollow.core.schema.HollowObjectSchema;
import com.netflix.hollow.core.schema.HollowObjectSchema.FieldType;
import com.netflix.hollow.core.schema.HollowSchema;
import com.netflix.hollow.core.schema.HollowSchema.SchemaType;
import com.netflix.hollow.core.write.objectmapper.RecordPrimaryKey;
import com.netflix.hollow.core.write.objectmapper.flatrecords.FlatRecord;
import com.netflix.hollow.core.write.objectmapper.flatrecords.FlatRecordWriter;
import com.netflix.hollow.core.write.objectmapper.flatrecords.HollowSchemaIdentifierMapper;
import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;

/**
 * Drives HollowProducer.Incremental from a scenario: each cycle is turned into the mutations
 * that lead from the previous cycle's top-level records to this cycle's (deletes by primary key,
 * add-or-modify for new and changed records).
 */
final class Incremental {
    private Incremental() {}

    /** A top-level record with its primary key resolved. */
    private static final class Keyed {
        final Scenario.Rec rec;
        final Object[] key;
        final String canonical;

        Keyed(Scenario.Rec rec, Object[] key) {
            this.rec = rec;
            this.key = key;
            this.canonical = Json.canonical(rec.data);
        }
    }

    static void runCycle(HollowProducer.Incremental producer, List<Scenario.Rec> previous, List<Scenario.Rec> current) {
        HollowDataset dataset = producer.getWriteEngine();
        Map<String, Keyed> before = index(dataset, previous);
        Map<String, Keyed> after = index(dataset, current);
        SchemaIds ids = new SchemaIds(dataset);

        producer.runIncrementalCycle(state -> {
            for (Map.Entry<String, Keyed> e : before.entrySet()) {
                if (!after.containsKey(e.getKey())) {
                    state.delete(new RecordPrimaryKey(e.getValue().rec.type, e.getValue().key));
                }
            }
            FlatRecordWriter writer = new FlatRecordWriter(dataset, ids);
            Ingest ingest = new Ingest(dataset, writer::write);
            for (Map.Entry<String, Keyed> e : after.entrySet()) {
                Keyed was = before.get(e.getKey());
                if (was != null && was.canonical.equals(e.getValue().canonical)) {
                    continue;
                }
                writer.reset();
                // Children are written first, so the top-level record is the flat record's last.
                ingest.add(e.getValue().rec.type, e.getValue().rec.data);
                FlatRecord flat = writer.generateFlatRecord();
                state.addOrModify(flat);
            }
        });
    }

    /** Indexes top-level records by type and primary key; a later duplicate key replaces an earlier one. */
    private static Map<String, Keyed> index(HollowDataset dataset, List<Scenario.Rec> records) {
        Map<String, Keyed> out = new LinkedHashMap<>();
        for (Scenario.Rec rec : records) {
            HollowSchema schema = dataset.getSchema(rec.type);
            if (schema == null || schema.getSchemaType() != SchemaType.OBJECT || ((HollowObjectSchema) schema).getPrimaryKey() == null) {
                throw new IllegalArgumentException("incremental produce needs a primary key on top-level type " + rec.type);
            }
            HollowObjectSchema object = (HollowObjectSchema) schema;
            PrimaryKey pk = object.getPrimaryKey();
            Map<String, Object> data = Json.object(rec.data);
            List<Object> values = new ArrayList<>();
            FieldType[] types = new FieldType[pk.numFields()];
            for (int i = 0; i < pk.numFields(); i++) {
                String path = pk.getFieldPath(i);
                int position = object.getPosition(path);
                if (position < 0 || object.getFieldType(position) == FieldType.REFERENCE) {
                    throw new IllegalArgumentException("incremental produce needs top-level scalar primary key fields; " + rec.type + " has " + path);
                }
                types[i] = object.getFieldType(position);
                values.add(data.get(path));
            }
            out.put(rec.type + "|" + Json.canonical(values), new Keyed(rec, Main.key(values, types)));
        }
        return out;
    }

    /** Identifies schemas by their position in the dataset, as flat records require. */
    private static final class SchemaIds implements HollowSchemaIdentifierMapper {
        private final HollowDataset dataset;
        private final List<HollowSchema> schemas;

        SchemaIds(HollowDataset dataset) {
            this.dataset = dataset;
            this.schemas = dataset.getSchemas();
        }

        @Override
        public HollowSchema getSchema(int identifier) {
            return schemas.get(identifier);
        }

        @Override
        public FieldType[] getPrimaryKeyFieldTypes(int identifier) {
            HollowSchema schema = getSchema(identifier);
            if (schema.getSchemaType() != SchemaType.OBJECT || ((HollowObjectSchema) schema).getPrimaryKey() == null) {
                return null;
            }
            PrimaryKey pk = ((HollowObjectSchema) schema).getPrimaryKey();
            FieldType[] types = new FieldType[pk.numFields()];
            for (int i = 0; i < types.length; i++) {
                types[i] = pk.getFieldType(dataset, i);
            }
            return types;
        }

        @Override
        public int getSchemaId(HollowSchema schema) {
            for (int i = 0; i < schemas.size(); i++) {
                if (schemas.get(i).equals(schema)) {
                    return i;
                }
            }
            throw new IllegalArgumentException("schema is not part of the dataset: " + schema.getName());
        }
    }
}
