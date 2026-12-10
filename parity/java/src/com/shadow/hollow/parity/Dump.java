// SPDX-License-Identifier: Apache-2.0

package com.shadow.hollow.parity;

import com.netflix.hollow.core.read.engine.HollowReadStateEngine;
import com.netflix.hollow.core.read.engine.HollowTypeReadState;
import com.netflix.hollow.core.read.engine.list.HollowListTypeReadState;
import com.netflix.hollow.core.read.engine.map.HollowMapTypeReadState;
import com.netflix.hollow.core.read.engine.object.HollowObjectTypeReadState;
import com.netflix.hollow.core.read.engine.set.HollowSetTypeReadState;
import com.netflix.hollow.core.read.iterator.HollowMapEntryOrdinalIterator;
import com.netflix.hollow.core.read.iterator.HollowOrdinalIterator;
import com.netflix.hollow.core.schema.HollowListSchema;
import com.netflix.hollow.core.schema.HollowMapSchema;
import com.netflix.hollow.core.schema.HollowObjectSchema;
import com.netflix.hollow.core.schema.HollowSchema;
import com.netflix.hollow.core.schema.HollowSetSchema;
import com.netflix.hollow.tools.checksum.HollowChecksum;
import java.io.BufferedWriter;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.BitSet;
import java.util.Collections;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.TreeMap;

/**
 * Writes the canonical parity dumps of a read state. The format is specified in parity/README.md
 * and must stay byte-identical with every other driver's output.
 */
final class Dump {
    private final HollowReadStateEngine engine;
    private final List<HollowTypeReadState> types = new ArrayList<>();
    private final Map<String, HollowTypeReadState> byName = new HashMap<>();
    private final Map<String, String[]> renderMemo = new HashMap<>();

    Dump(HollowReadStateEngine engine) {
        this.engine = engine;
        types.addAll(engine.getTypeStates());
        types.sort((a, b) -> a.getSchema().getName().compareTo(b.getSchema().getName()));
        for (HollowTypeReadState t : types) {
            byName.put(t.getSchema().getName(), t);
        }
    }

    // ---- ordinal dump -------------------------------------------------------------------------

    void writeOrdinal(Path out, long consumerVersion, List<String> transitions) throws IOException {
        try (BufferedWriter w = Files.newBufferedWriter(out, StandardCharsets.US_ASCII)) {
            w.write("#hollow-parity-dump v1 ordinal\n");
            if (consumerVersion != Long.MIN_VALUE) {
                w.write("version " + consumerVersion + "\n");
                w.write("transitions " + String.join(",", transitions) + "\n");
            }
            for (Map.Entry<String, String> tag : new TreeMap<>(engine.getHeaderTags()).entrySet()) {
                w.write("tag " + Json.quote(tag.getKey()) + " " + Json.quote(tag.getValue()) + "\n");
            }
            StringBuilder sb = new StringBuilder();
            for (HollowTypeReadState t : types) {
                BitSet populated = t.getPopulatedOrdinals();
                sb.setLength(0);
                sb.append("type ").append(t.getSchema().getName()).append(' ').append(t.getSchema().getSchemaType())
                        .append(" count=").append(populated.cardinality())
                        .append(" max=").append(populated.length() - 1)
                        .append(" shards=").append(t.numShards()).append('\n');
                sb.append("schema ");
                schemaLine(sb, t.getSchema());
                sb.append('\n');
                w.write(sb.toString());
                for (int ordinal = populated.nextSetBit(0); ordinal >= 0; ordinal = populated.nextSetBit(ordinal + 1)) {
                    sb.setLength(0);
                    sb.append(ordinal).append('\t');
                    ordinalRecord(sb, t, ordinal);
                    sb.append('\n');
                    w.write(sb.toString());
                }
            }
        }
    }

    /** Writes the state's HollowChecksum, kept apart from the record dump so each is judged alone. */
    void writeChecksum(Path out) throws IOException {
        int checksum = HollowChecksum.forStateEngineWithCommonSchemas(engine, engine).intValue();
        Files.write(out, ("#hollow-parity-dump v1 checksum\nchecksum " + checksum + "\n").getBytes(StandardCharsets.US_ASCII));
    }

    private void ordinalRecord(StringBuilder sb, HollowTypeReadState t, int ordinal) {
        switch (t.getSchema().getSchemaType()) {
            case OBJECT: {
                HollowObjectTypeReadState o = (HollowObjectTypeReadState) t;
                HollowObjectSchema schema = o.getSchema();
                for (int f = 0; f < schema.numFields(); f++) {
                    if (f > 0) {
                        sb.append('\t');
                    }
                    if (schema.getFieldType(f) == HollowObjectSchema.FieldType.REFERENCE) {
                        int ref = o.readOrdinal(ordinal, f);
                        if (ref < 0) {
                            sb.append('~');
                        } else {
                            sb.append('@').append(ref);
                        }
                    } else {
                        scalar(sb, o, ordinal, f);
                    }
                }
                break;
            }
            case LIST: {
                HollowListTypeReadState l = (HollowListTypeReadState) t;
                int size = l.size(ordinal);
                sb.append('[');
                for (int i = 0; i < size; i++) {
                    if (i > 0) {
                        sb.append(',');
                    }
                    sb.append(l.getElementOrdinal(ordinal, i));
                }
                sb.append(']');
                break;
            }
            case SET: {
                HollowOrdinalIterator it = ((HollowSetTypeReadState) t).ordinalIterator(ordinal);
                sb.append('{');
                boolean first = true;
                for (int e = it.next(); e != HollowOrdinalIterator.NO_MORE_ORDINALS; e = it.next()) {
                    if (!first) {
                        sb.append(',');
                    }
                    first = false;
                    sb.append(e);
                }
                sb.append('}');
                break;
            }
            case MAP: {
                HollowMapEntryOrdinalIterator it = ((HollowMapTypeReadState) t).ordinalIterator(ordinal);
                sb.append('{');
                boolean first = true;
                while (it.next()) {
                    if (!first) {
                        sb.append(',');
                    }
                    first = false;
                    sb.append(it.getKey()).append(':').append(it.getValue());
                }
                sb.append('}');
                break;
            }
            default:
                throw new IllegalStateException();
        }
    }

    /** Appends a non-reference field value in canonical form ({@code ~} for null). */
    private static void scalar(StringBuilder sb, HollowObjectTypeReadState o, int ordinal, int f) {
        if (o.isNull(ordinal, f)) {
            sb.append('~');
            return;
        }
        switch (o.getSchema().getFieldType(f)) {
            case INT:
                sb.append(o.readInt(ordinal, f));
                break;
            case LONG:
                sb.append(o.readLong(ordinal, f));
                break;
            case BOOLEAN:
                sb.append(o.readBoolean(ordinal, f).booleanValue());
                break;
            case FLOAT:
                sb.append('f');
                hex(sb, Float.floatToRawIntBits(o.readFloat(ordinal, f)) & 0xFFFFFFFFL, 8);
                break;
            case DOUBLE:
                sb.append('d');
                hex(sb, Double.doubleToRawLongBits(o.readDouble(ordinal, f)), 16);
                break;
            case STRING:
                Json.quote(sb, o.readString(ordinal, f));
                break;
            case BYTES:
                sb.append('x');
                for (byte b : o.readBytes(ordinal, f)) {
                    hex(sb, b & 0xFF, 2);
                }
                break;
            default:
                throw new IllegalStateException();
        }
    }

    private static void hex(StringBuilder sb, long value, int digits) {
        for (int shift = (digits - 1) * 4; shift >= 0; shift -= 4) {
            sb.append(Character.forDigit((int) ((value >>> shift) & 0xF), 16));
        }
    }

    static void schemaLine(StringBuilder sb, HollowSchema schema) {
        switch (schema.getSchemaType()) {
            case OBJECT: {
                HollowObjectSchema o = (HollowObjectSchema) schema;
                sb.append("OBJECT ").append(o.getName());
                if (o.getPrimaryKey() != null) {
                    sb.append(" pk(").append(String.join(",", o.getPrimaryKey().getFieldPaths())).append(')');
                }
                sb.append(" {");
                for (int f = 0; f < o.numFields(); f++) {
                    if (f > 0) {
                        sb.append(',');
                    }
                    sb.append(o.getFieldName(f)).append(':').append(o.getFieldType(f));
                    if (o.getFieldType(f) == HollowObjectSchema.FieldType.REFERENCE) {
                        sb.append('(').append(o.getReferencedType(f)).append(')');
                    }
                }
                sb.append('}');
                break;
            }
            case LIST:
                sb.append("LIST ").append(schema.getName()).append('<').append(((HollowListSchema) schema).getElementType()).append('>');
                break;
            case SET: {
                HollowSetSchema s = (HollowSetSchema) schema;
                sb.append("SET ").append(s.getName()).append('<').append(s.getElementType()).append('>');
                if (s.getHashKey() != null) {
                    sb.append(" hk(").append(String.join(",", s.getHashKey().getFieldPaths())).append(')');
                }
                break;
            }
            case MAP: {
                HollowMapSchema m = (HollowMapSchema) schema;
                sb.append("MAP ").append(m.getName()).append('<').append(m.getKeyType()).append(',').append(m.getValueType()).append('>');
                if (m.getHashKey() != null) {
                    sb.append(" hk(").append(String.join(",", m.getHashKey().getFieldPaths())).append(')');
                }
                break;
            }
            default:
                throw new IllegalStateException();
        }
    }

    // ---- logical dump -------------------------------------------------------------------------

    void writeLogical(Path out) throws IOException {
        try (BufferedWriter w = Files.newBufferedWriter(out, StandardCharsets.US_ASCII)) {
            w.write("#hollow-parity-dump v1 logical\n");
            StringBuilder sb = new StringBuilder();
            for (HollowTypeReadState t : types) {
                BitSet populated = t.getPopulatedOrdinals();
                List<String> rendered = new ArrayList<>(populated.cardinality());
                for (int ordinal = populated.nextSetBit(0); ordinal >= 0; ordinal = populated.nextSetBit(ordinal + 1)) {
                    rendered.add(render(t, ordinal));
                }
                Collections.sort(rendered);
                sb.setLength(0);
                sb.append("type ").append(t.getSchema().getName()).append(' ').append(t.getSchema().getSchemaType())
                        .append(" count=").append(rendered.size()).append('\n');
                sb.append("schema ");
                schemaLine(sb, t.getSchema());
                sb.append('\n');
                w.write(sb.toString());
                for (String r : rendered) {
                    w.write(r);
                    w.write('\n');
                }
            }
        }
    }

    /** Renders a record with every reference inlined, so the text is independent of ordinals. */
    private String render(HollowTypeReadState t, int ordinal) {
        String[] memo = renderMemo.computeIfAbsent(t.getSchema().getName(), k -> new String[t.maxOrdinal() + 1]);
        if (ordinal < memo.length && memo[ordinal] != null) {
            return memo[ordinal];
        }
        StringBuilder sb = new StringBuilder();
        switch (t.getSchema().getSchemaType()) {
            case OBJECT: {
                HollowObjectTypeReadState o = (HollowObjectTypeReadState) t;
                HollowObjectSchema schema = o.getSchema();
                sb.append('(');
                for (int f = 0; f < schema.numFields(); f++) {
                    if (f > 0) {
                        sb.append(',');
                    }
                    if (schema.getFieldType(f) == HollowObjectSchema.FieldType.REFERENCE) {
                        int ref = o.readOrdinal(ordinal, f);
                        sb.append(ref < 0 ? "~" : renderRef(schema.getReferencedType(f), ref));
                    } else {
                        scalar(sb, o, ordinal, f);
                    }
                }
                sb.append(')');
                break;
            }
            case LIST: {
                HollowListTypeReadState l = (HollowListTypeReadState) t;
                String elementType = ((HollowListSchema) t.getSchema()).getElementType();
                int size = l.size(ordinal);
                sb.append('[');
                for (int i = 0; i < size; i++) {
                    if (i > 0) {
                        sb.append(',');
                    }
                    sb.append(renderRef(elementType, l.getElementOrdinal(ordinal, i)));
                }
                sb.append(']');
                break;
            }
            case SET: {
                String elementType = ((HollowSetSchema) t.getSchema()).getElementType();
                List<String> parts = new ArrayList<>();
                HollowOrdinalIterator it = ((HollowSetTypeReadState) t).ordinalIterator(ordinal);
                for (int e = it.next(); e != HollowOrdinalIterator.NO_MORE_ORDINALS; e = it.next()) {
                    parts.add(renderRef(elementType, e));
                }
                Collections.sort(parts);
                sb.append('{').append(String.join(",", parts)).append('}');
                break;
            }
            case MAP: {
                HollowMapSchema schema = (HollowMapSchema) t.getSchema();
                List<String> parts = new ArrayList<>();
                HollowMapEntryOrdinalIterator it = ((HollowMapTypeReadState) t).ordinalIterator(ordinal);
                while (it.next()) {
                    parts.add(renderRef(schema.getKeyType(), it.getKey()) + "=" + renderRef(schema.getValueType(), it.getValue()));
                }
                Collections.sort(parts);
                sb.append('{').append(String.join(",", parts)).append('}');
                break;
            }
            default:
                throw new IllegalStateException();
        }
        String out = sb.toString();
        if (ordinal < memo.length) {
            memo[ordinal] = out;
        }
        return out;
    }

    private String renderRef(String type, int ordinal) {
        HollowTypeReadState t = byName.get(type);
        if (t == null) {
            return "?" + type; // referenced type was filtered out of this state
        }
        return render(t, ordinal);
    }
}
