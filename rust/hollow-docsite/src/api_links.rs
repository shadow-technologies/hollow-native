// SPDX-License-Identifier: Apache-2.0

//! The items of `hollow-native` that the documentation site links to on
//! docs.rs, generated from `docs/.includes/api-links.md` by
//! `go test ./internal/docsite -run TestDocsAPILinks -update` (from `go/`):
//! do not edit. This crate compiles only when every linked item exists (the
//! `use` items below), and its documentation builds with
//! `RUSTDOCFLAGS="-D warnings"` only when every linked method and variant
//! exists too (the links below).
//!
//! - [`hollow_native::Hollow`]
//! - [`hollow_native::blob`]
//! - [`hollow_native::blob::Blob`]
//! - [`hollow_native::blob::BlobHeader`]
//! - [`hollow_native::blob::Compressor`]
//! - [`hollow_native::blob::header_tags`]
//! - [`hollow_native::codegen`]
//! - [`hollow_native::codegen::generate`]
//! - [`hollow_native::codegen::names`]
//! - [`hollow_native::consumer`]
//! - [`hollow_native::consumer::AnnouncementWatcher`]
//! - [`hollow_native::consumer::Attach`]
//! - [`hollow_native::consumer::Attachment`]
//! - [`hollow_native::consumer::BlobRetriever`]
//! - [`hollow_native::consumer::Bundle`]
//! - [`hollow_native::consumer::BundleReader`]
//! - [`hollow_native::consumer::CancelToken`]
//! - [`hollow_native::consumer::Consumer`]
//! - [`hollow_native::consumer::Consumer::attach`]
//! - [`hollow_native::consumer::Consumer::attach_index`]
//! - [`hollow_native::consumer::Consumer::builder`]
//! - [`hollow_native::consumer::Consumer::current`]
//! - [`hollow_native::consumer::Consumer::refresh`]
//! - [`hollow_native::consumer::Consumer::refresh_to`]
//! - [`hollow_native::consumer::Consumer::refresh_with`]
//! - [`hollow_native::consumer::ConsumerBuilder`]
//! - [`hollow_native::consumer::DoubleSnapshotConfig`]
//! - [`hollow_native::consumer::Error::AttachmentFailed`]
//! - [`hollow_native::consumer::FilesystemAnnouncementWatcher`]
//! - [`hollow_native::consumer::FilesystemRetriever`]
//! - [`hollow_native::consumer::Follower`]
//! - [`hollow_native::consumer::Metrics`]
//! - [`hollow_native::consumer::MetricsCollector`]
//! - [`hollow_native::consumer::RefreshListener`]
//! - [`hollow_native::consumer::VersionInfo`]
//! - [`hollow_native::consumer::choose_delta`]
//! - [`hollow_native::diff`]
//! - [`hollow_native::history`]
//! - [`hollow_native::index`]
//! - [`hollow_native::index::Error`]
//! - [`hollow_native::index::Error::InvalidFieldPath`]
//! - [`hollow_native::index::HashIndex`]
//! - [`hollow_native::index::HashIndex::approx_heap_size`]
//! - [`hollow_native::index::HashIndex::new`]
//! - [`hollow_native::index::HashIndex::with_select`]
//! - [`hollow_native::index::Matches`]
//! - [`hollow_native::index::UniqueKeyIndex`]
//! - [`hollow_native::index::UniqueKeyIndex::approx_heap_size`]
//! - [`hollow_native::index::UniqueKeyIndex::check_key`]
//! - [`hollow_native::index::UniqueKeyIndex::new`]
//! - [`hollow_native::index::UniqueKeyIndex::primary_key`]
//! - [`hollow_native::index::Updatable`]
//! - [`hollow_native::model`]
//! - [`hollow_native::model::AttachIndex`]
//! - [`hollow_native::model::EnumRef`]
//! - [`hollow_native::model::Error`]
//! - [`hollow_native::model::HashIndex`]
//! - [`hollow_native::model::HollowType::read_owned`]
//! - [`hollow_native::model::ListRef`]
//! - [`hollow_native::model::MapOf`]
//! - [`hollow_native::model::MapRef`]
//! - [`hollow_native::model::Model`]
//! - [`hollow_native::model::Model::hash_index`]
//! - [`hollow_native::model::Model::hash_index_with_select`]
//! - [`hollow_native::model::Model::primary_key_index`]
//! - [`hollow_native::model::Model::schemas`]
//! - [`hollow_native::model::Model::unique_index`]
//! - [`hollow_native::model::PrimaryKeyIndex`]
//! - [`hollow_native::model::PrimaryKeyIndex::find`]
//! - [`hollow_native::model::SetOf`]
//! - [`hollow_native::model::SetRef`]
//! - [`hollow_native::model::UniqueIndex`]
//! - [`hollow_native::model::View`]
//! - [`hollow_native::producer`]
//! - [`hollow_native::producer::Announcer`]
//! - [`hollow_native::producer::Cycle`]
//! - [`hollow_native::producer::Error`]
//! - [`hollow_native::producer::Error::Populate`]
//! - [`hollow_native::producer::Error::Validation`]
//! - [`hollow_native::producer::InMemoryBlobStager`]
//! - [`hollow_native::producer::InMemoryPublisher`]
//! - [`hollow_native::producer::IncrementalProducer`]
//! - [`hollow_native::producer::Listener`]
//! - [`hollow_native::producer::Metrics`]
//! - [`hollow_native::producer::MetricsCollector`]
//! - [`hollow_native::producer::ProducedState`]
//! - [`hollow_native::producer::Producer`]
//! - [`hollow_native::producer::Producer::builder`]
//! - [`hollow_native::producer::Producer::initialize_data_model`]
//! - [`hollow_native::producer::Producer::restore`]
//! - [`hollow_native::producer::Producer::run_cycle`]
//! - [`hollow_native::producer::ProducerBuilder`]
//! - [`hollow_native::producer::ProducerBuilder::build_incremental`]
//! - [`hollow_native::producer::Publisher`]
//! - [`hollow_native::producer::Publisher::withdraw`]
//! - [`hollow_native::producer::StagedBlob`]
//! - [`hollow_native::producer::validation`]
//! - [`hollow_native::producer::validation::DuplicateDataDetectionValidator`]
//! - [`hollow_native::producer::validation::MinimumRecordCountValidator`]
//! - [`hollow_native::producer::validation::NullPrimaryKeyFieldValidator`]
//! - [`hollow_native::producer::validation::ObjectModificationValidator`]
//! - [`hollow_native::producer::validation::PercentChangeThreshold`]
//! - [`hollow_native::producer::validation::RecordCountPercentChangeValidator`]
//! - [`hollow_native::producer::validation::RecordCountVarianceValidator`]
//! - [`hollow_native::producer::validation::ValidationResult`]
//! - [`hollow_native::producer::validation::ValidationResult::builder`]
//! - [`hollow_native::producer::validation::ValidationStatus`]
//! - [`hollow_native::producer::validation::Validator`]
//! - [`hollow_native::producer::validation::Validator::listener`]
//! - [`hollow_native::producer::validation::from_fn`]
//! - [`hollow_native::read`]
//! - [`hollow_native::read::Column`]
//! - [`hollow_native::read::Error::Decode`]
//! - [`hollow_native::read::Error::DeltaMismatch`]
//! - [`hollow_native::read::FieldValue`]
//! - [`hollow_native::read::HollowStr`]
//! - [`hollow_native::read::Key`]
//! - [`hollow_native::read::KeyValue`]
//! - [`hollow_native::read::MapRecord::find`]
//! - [`hollow_native::read::ObjectRecord`]
//! - [`hollow_native::read::ObjectState`]
//! - [`hollow_native::read::Ordinal`]
//! - [`hollow_native::read::OrdinalSet`]
//! - [`hollow_native::read::ReadOptions`]
//! - [`hollow_native::read::ReadState`]
//! - [`hollow_native::read::ReadState::apply_delta`]
//! - [`hollow_native::read::ReadState::changes_since`]
//! - [`hollow_native::read::ReadState::checksum`]
//! - [`hollow_native::read::ReadState::checksum_with_common_schemas`]
//! - [`hollow_native::read::ReadState::object_type`]
//! - [`hollow_native::read::ReadState::read_snapshot`]
//! - [`hollow_native::read::SetRecord::find`]
//! - [`hollow_native::read::TypeFilter`]
//! - [`hollow_native::schema`]
//! - [`hollow_native::schema::Schema`]
//! - [`hollow_native::schema::Schema::parse`]
//! - [`hollow_native::schema::parse_all`]
//! - [`hollow_native::stringifier`]
//! - [`hollow_native::write`]
//! - [`hollow_native::write::CompactionConfig`]
//! - [`hollow_native::write::Error::Value`]
//! - [`hollow_native::write::Mutations`]
//! - [`hollow_native::write::RecordBuilder`]
//! - [`hollow_native::write::WriteState`]
//! - [`hollow_native::write::WriteState::add_type_with_shards`]
//! - [`hollow_native::write::WriteState::apply_mutations`]
//! - [`hollow_native::write::Writer`]
//! - [`hollow_native::write::Writer::add`]

#![allow(unused_imports)]

use hollow_native::Hollow as _;
use hollow_native::blob as _;
use hollow_native::blob::Blob as _;
use hollow_native::blob::BlobHeader as _;
use hollow_native::blob::Compressor as _;
use hollow_native::blob::header_tags as _;
use hollow_native::codegen as _;
use hollow_native::codegen::generate as _;
use hollow_native::codegen::names as _;
use hollow_native::consumer as _;
use hollow_native::consumer::AnnouncementWatcher as _;
use hollow_native::consumer::Attach as _;
use hollow_native::consumer::Attachment as _;
use hollow_native::consumer::BlobRetriever as _;
use hollow_native::consumer::Bundle as _;
use hollow_native::consumer::BundleReader as _;
use hollow_native::consumer::CancelToken as _;
use hollow_native::consumer::Consumer as _;
use hollow_native::consumer::ConsumerBuilder as _;
use hollow_native::consumer::DoubleSnapshotConfig as _;
use hollow_native::consumer::Error as _;
use hollow_native::consumer::FilesystemAnnouncementWatcher as _;
use hollow_native::consumer::FilesystemRetriever as _;
use hollow_native::consumer::Follower as _;
use hollow_native::consumer::Metrics as _;
use hollow_native::consumer::MetricsCollector as _;
use hollow_native::consumer::RefreshListener as _;
use hollow_native::consumer::VersionInfo as _;
use hollow_native::consumer::choose_delta as _;
use hollow_native::diff as _;
use hollow_native::history as _;
use hollow_native::index as _;
use hollow_native::index::Error as _;
use hollow_native::index::HashIndex as _;
use hollow_native::index::Matches as _;
use hollow_native::index::UniqueKeyIndex as _;
use hollow_native::index::Updatable as _;
use hollow_native::model as _;
use hollow_native::model::AttachIndex as _;
use hollow_native::model::EnumRef as _;
use hollow_native::model::Error as _;
use hollow_native::model::HashIndex as _;
use hollow_native::model::HollowType as _;
use hollow_native::model::ListRef as _;
use hollow_native::model::MapOf as _;
use hollow_native::model::MapRef as _;
use hollow_native::model::Model as _;
use hollow_native::model::PrimaryKeyIndex as _;
use hollow_native::model::SetOf as _;
use hollow_native::model::SetRef as _;
use hollow_native::model::UniqueIndex as _;
use hollow_native::model::View as _;
use hollow_native::producer as _;
use hollow_native::producer::Announcer as _;
use hollow_native::producer::Cycle as _;
use hollow_native::producer::Error as _;
use hollow_native::producer::InMemoryBlobStager as _;
use hollow_native::producer::InMemoryPublisher as _;
use hollow_native::producer::IncrementalProducer as _;
use hollow_native::producer::Listener as _;
use hollow_native::producer::Metrics as _;
use hollow_native::producer::MetricsCollector as _;
use hollow_native::producer::ProducedState as _;
use hollow_native::producer::Producer as _;
use hollow_native::producer::ProducerBuilder as _;
use hollow_native::producer::Publisher as _;
use hollow_native::producer::StagedBlob as _;
use hollow_native::producer::validation as _;
use hollow_native::producer::validation::DuplicateDataDetectionValidator as _;
use hollow_native::producer::validation::MinimumRecordCountValidator as _;
use hollow_native::producer::validation::NullPrimaryKeyFieldValidator as _;
use hollow_native::producer::validation::ObjectModificationValidator as _;
use hollow_native::producer::validation::PercentChangeThreshold as _;
use hollow_native::producer::validation::RecordCountPercentChangeValidator as _;
use hollow_native::producer::validation::RecordCountVarianceValidator as _;
use hollow_native::producer::validation::ValidationResult as _;
use hollow_native::producer::validation::ValidationStatus as _;
use hollow_native::producer::validation::Validator as _;
use hollow_native::producer::validation::from_fn as _;
use hollow_native::read as _;
use hollow_native::read::Column as _;
use hollow_native::read::Error as _;
use hollow_native::read::FieldValue as _;
use hollow_native::read::HollowStr as _;
use hollow_native::read::Key as _;
use hollow_native::read::KeyValue as _;
use hollow_native::read::MapRecord as _;
use hollow_native::read::ObjectRecord as _;
use hollow_native::read::ObjectState as _;
use hollow_native::read::Ordinal as _;
use hollow_native::read::OrdinalSet as _;
use hollow_native::read::ReadOptions as _;
use hollow_native::read::ReadState as _;
use hollow_native::read::SetRecord as _;
use hollow_native::read::TypeFilter as _;
use hollow_native::schema as _;
use hollow_native::schema::Schema as _;
use hollow_native::schema::parse_all as _;
use hollow_native::stringifier as _;
use hollow_native::write as _;
use hollow_native::write::CompactionConfig as _;
use hollow_native::write::Error as _;
use hollow_native::write::Mutations as _;
use hollow_native::write::RecordBuilder as _;
use hollow_native::write::WriteState as _;
use hollow_native::write::Writer as _;
