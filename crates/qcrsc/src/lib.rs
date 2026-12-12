#![doc = include_str!("../README.md")]

pub mod config;
pub mod correct;
pub mod csaps;
pub mod forest;
pub mod numeric;
pub mod pca;
pub mod pipeline;
pub mod robust;
pub mod smooth;
pub mod stats;
pub mod tidy;

pub use config::Config;
pub use tidy::{Dataset, SampleType};
