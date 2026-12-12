// SPDX-License-Identifier: Apache-2.0

//! The structs generated from `movie.hollow` by the build script: what a
//! consumer that has only the schema of the movie data set uses.

include!(concat!(env!("OUT_DIR"), "/movie_api.rs"));
