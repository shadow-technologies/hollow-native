// SPDX-License-Identifier: Apache-2.0

package com.shadow.hollow.fixtures;

import com.netflix.hollow.core.read.HollowBlobInput;
import com.netflix.hollow.core.read.engine.HollowBlobReader;
import com.netflix.hollow.core.read.engine.HollowReadStateEngine;
import com.netflix.hollow.tools.checksum.HollowChecksum;
import java.io.FileInputStream;

public final class PrintChecksum {
    private PrintChecksum() {}

    public static void main(String[] args) throws Exception {
        if (args.length != 1) {
            throw new IllegalArgumentException("usage: PrintChecksum <snapshot>");
        }
        HollowReadStateEngine engine = new HollowReadStateEngine();
        try (FileInputStream fis = new FileInputStream(args[0])) {
            new HollowBlobReader(engine).readSnapshot(HollowBlobInput.serial(fis));
        }
        System.out.println(HollowChecksum.forStateEngine(engine).intValue());
    }
}
