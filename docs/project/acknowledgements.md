# Acknowledgements

This page credits the work this project and its documentation build on.
{ .hn-lead }

Hollow was created at Netflix by Drew Koszewnik with the Data Platform
Technologies team, and is developed in the open at
[github.com/Netflix/hollow](https://github.com/Netflix/hollow). The
implementations in this repository follow the Java implementation's format
and behaviour, which they use as their reference (see
[Reference baseline](../compatibility/reference-baseline.md)).

## The Hollow documentation

Hollow's own documentation is published at [hollow.how](https://hollow.how);
its source is the `docs` directory of the Hollow repository (included in this
repository under `third_party/hollow-java/docs`). That documentation is
Copyright 2016 Netflix, Inc., and licensed under the
[Apache License, Version 2.0](https://www.apache.org/licenses/LICENSE-2.0).

What this site takes from it:

* facts about Hollow's format and behaviour, such as the blob types, the
  in-memory layout, the rules for field paths and hash keys, the conventions
  of the object mapper, and the schema language;
* the example data model of movies and actors and its sample records (The
  Matrix, Beasts of No Nation, Pulp Fiction, Goodfellas, Inception, Event
  Horizon), from its Getting Started guide;
* the advice on pinning and unpinning, restoring at startup, namespacing and
  grouping fields, and backwards compatibility, restated for this project;
* some structure: the first version of this site followed hollow.how's page
  set, and parts of the concept pages and of the Go section still cover
  topics in the order hollow.how does.

The site's structure, its information architecture of shared concept pages
and per-language sections, and its visual design are this project's own. The
text was written for this site; it is not a copy of hollow.how's prose. Where
hollow.how describes a Java feature that an implementation here does not
have, this site says so instead of documenting it. No images, logos or
styles were copied; the diagrams are text, and the mark was drawn for this
project.

Hollow's `NOTICE` file also credits Thomas Wang's 32-bit mix function, based
on an original suggestion by Robert Jenkins, and Yonik Seeley's
implementation of the MurmurHash3 algorithm, which Austin Appleby created and
placed in the public domain.

## Tools

This site is built with [Zensical](https://zensical.org), by the team behind
[Material for MkDocs](https://squidfunk.github.io/mkdocs-material/), whose
design its classic variant carries on, and on
[MkDocs](https://www.mkdocs.org)' configuration format.
