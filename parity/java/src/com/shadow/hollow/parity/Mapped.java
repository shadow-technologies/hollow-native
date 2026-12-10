// SPDX-License-Identifier: Apache-2.0

package com.shadow.hollow.parity;

import com.netflix.hollow.api.producer.HollowProducer;
import com.netflix.hollow.api.producer.fs.HollowFilesystemPublisher;
import com.netflix.hollow.core.write.objectmapper.HollowCollectionTypeName;
import com.netflix.hollow.core.write.objectmapper.HollowHashKey;
import com.netflix.hollow.core.write.objectmapper.HollowInline;
import com.netflix.hollow.core.write.objectmapper.HollowMapTypeName;
import com.netflix.hollow.core.write.objectmapper.HollowPrimaryKey;
import com.netflix.hollow.core.write.objectmapper.HollowShardLargeType;
import com.netflix.hollow.core.write.objectmapper.HollowTransient;
import com.netflix.hollow.core.write.objectmapper.HollowTypeName;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.Paths;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Date;
import java.util.HashMap;
import java.util.HashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;

/**
 * The {@code produce-mapped} command: a fixed data model of annotated classes, published through
 * Hollow's object mapper ({@code WriteState.add}) over four cycles. The Go driver defines the same
 * model as structs (go/parity/godriver/mapped.go) and builds the same data with the same formulas;
 * the suite's produce/object-mapper check compares what the two publish.
 */
final class Mapped {
    private Mapped() {}

    static final int CYCLES = 4;

    enum Genre { DRAMA, COMEDY, ACTION, DOCUMENTARY }

    @HollowPrimaryKey(fields = {"id"})
    static final class Person {
        long id;
        @HollowInline String name;

        Person(long id) {
            this.id = id;
            this.name = "Person " + id;
        }
    }

    /** A nested object several movies share. */
    static final class Studio {
        String name;
        @HollowInline String country;

        Studio(int k) {
            this.name = "Studio " + k;
            this.country = new String[] {"US", "UK", "FR"}[k];
        }
    }

    static final class Country {
        @HollowInline String code;

        Country(String code) {
            this.code = code;
        }
    }

    @HollowTypeName(name = "Release")
    @HollowPrimaryKey(fields = {"country.code", "year"})
    @HollowShardLargeType(numShards = 4)
    static final class ReleaseInfo {
        Country country;
        int year;

        ReleaseInfo(String code, int year) {
            this.country = new Country(code);
            this.year = year;
        }
    }

    @HollowPrimaryKey(fields = {"id"})
    static final class Movie {
        long id;
        int year;
        short runtime;
        byte ageRating;
        char grade;
        boolean released;
        float rating;
        double score;
        String title;
        @HollowInline String code;
        @HollowTypeName(name = "MovieTitle") String originalTitle;
        String tagline;
        Integer budget;
        @HollowInline Long boxOffice;
        Short sequelNumber;
        Byte region;
        Character initial;
        Boolean color;
        Float aspect;
        Double gross;
        Long views;
        byte[] poster;
        Genre genre;
        Date premiere;
        Studio studio;
        List<Person> cast;
        Set<String> tags;
        Set<Person> crew;
        @HollowTypeName(name = "CrewByName") @HollowHashKey(fields = "name") Set<Person> crewByName;
        Map<String, Integer> ratings;
        @HollowTypeName(name = "Awards")
        @HollowMapTypeName(keyTypeName = "AwardName", valueTypeName = "AwardYear")
        Map<String, Integer> awards;
        @HollowCollectionTypeName(elementTypeName = "Keyword") List<String> keywords;
        @HollowShardLargeType(numShards = 2) Set<ReleaseInfo> releases;
        transient String cache;
        @HollowTransient String note;
    }

    /** Whether movie {@code id} is part of the state of cycle {@code c} (1-based). */
    static boolean present(int id, int c) {
        return id >= c && id <= 9 + 2 * c && id % 7 != c;
    }

    /** How many times movie {@code id} has changed by cycle {@code c}. */
    static int revision(int id, int c) {
        int r = 0;
        for (int k = 2; k <= c; k++) {
            if ((id * 7 + k) % 5 == 0) {
                r++;
            }
        }
        return r;
    }

    static Movie movie(int i, int c, Studio[] studios) {
        int r = revision(i, c);
        Movie m = new Movie();
        m.id = i;
        m.year = 1990 + i + r;
        m.runtime = (short) (90 + i);
        m.ageRating = (byte) (i % 18 - 5);
        m.grade = (char) ('A' + i % 5);
        m.released = i % 2 == 0;
        m.rating = (i % 10) * 0.5f;
        m.score = i * 1.25 + r;
        m.title = "Title " + i + (r > 0 ? " r" + r : "");
        m.code = "C" + i;
        m.originalTitle = "Original " + (i % 3);
        m.tagline = i % 3 == 0 ? null : "Tagline " + (i % 4);
        m.budget = i % 4 == 0 ? null : Integer.valueOf(i * 1000 + r);
        m.boxOffice = i % 5 == 0 ? null : Long.valueOf(i * 1000000L);
        m.sequelNumber = (short) (i % 3);
        m.region = (byte) (i % 4 - 2);
        m.initial = (char) ('a' + i % 26);
        m.color = i % 3 != 1;
        m.aspect = 1.5f + (i % 3) * 0.25f;
        m.gross = i % 6 == 0 ? null : Double.valueOf(i * 2.5);
        m.views = i * 100L + r;
        m.poster = i % 5 == 1 ? null : new byte[] {(byte) i, (byte) (i * 3), (byte) r};
        m.genre = Genre.values()[i % 4];
        m.premiere = i % 7 == 0 ? null : new Date(1_600_000_000_000L + i * 86_400_000L + r * 1000L);
        m.studio = i % 6 == 5 ? null : studios[i % 3];
        if (i % 8 != 7) {
            m.cast = new ArrayList<>(Arrays.asList(new Person(i % 5), new Person(i % 5 + 1)));
            if (r > 0) {
                m.cast.add(new Person(10 + r));
            }
        }
        m.tags = new HashSet<>();
        if (i % 9 != 0) {
            m.tags.add("tag" + (i % 3));
            m.tags.add("tag" + (i % 4 + 10));
        }
        m.crew = new HashSet<>(Arrays.asList(new Person(i % 4), new Person(i % 4 + 2)));
        m.crewByName = new HashSet<>(Arrays.asList(new Person(i % 4), new Person(i % 4 + 2)));
        m.ratings = new HashMap<>();
        m.ratings.put("imdb", i % 10);
        m.ratings.put("rt", (i * 7) % 100 + r);
        m.awards = new HashMap<>();
        if (i % 2 == 0) {
            m.awards.put("Best " + (i % 3), 2000 + i);
        }
        m.keywords = Arrays.asList("kw" + (i % 5), "kw" + (i % 2));
        m.releases = new HashSet<>(Arrays.asList(new ReleaseInfo("US", 2000 + i % 3), new ReleaseInfo("UK", 2001)));
        m.cache = "not published";
        m.note = "not published";
        return m;
    }

    /** {@code produce-mapped --out DIR}: publishes versions 1..CYCLES into DIR. */
    static void produce(Main.Args a) throws Exception {
        Path out = Paths.get(a.require("out"));
        Files.createDirectories(out);
        Path staging = Files.createTempDirectory("hollow-parity-staging");
        long[] version = {0};
        HollowProducer producer = HollowProducer.withPublisher(new HollowFilesystemPublisher(out))
                .withBlobStagingDir(staging.toFile())
                .withNumStatesBetweenSnapshots(0)
                .withVersionMinter(() -> ++version[0])
                .build();
        try {
            producer.initializeDataModel(Movie.class);
            Studio[] studios = {new Studio(0), new Studio(1), new Studio(2)};
            for (int c = 1; c <= CYCLES; c++) {
                int cycle = c;
                producer.runCycle(state -> {
                    for (int i = 1; i <= 9 + 2 * CYCLES; i++) {
                        if (present(i, cycle)) {
                            state.add(movie(i, cycle, studios));
                        }
                    }
                });
            }
        } finally {
            try (java.util.stream.Stream<Path> paths = Files.walk(staging)) {
                paths.sorted(java.util.Comparator.reverseOrder()).forEach(p -> p.toFile().delete());
            }
        }
    }
}
