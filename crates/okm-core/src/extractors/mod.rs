mod common;
mod krkr;
mod renpy;
mod rgss;
mod srpg;
mod tyrano;
mod wolf;

#[cfg(test)]
mod tests;

pub use common::{decode_bytes_smart, read_text_smart};
pub use krkr::{extract_krkr_deep, inspect_krkr_xp3_scripts};
pub use renpy::extract_renpy_deep;
pub(crate) use renpy::extract_rpa_title_image;
pub use rgss::extract_rgss_static;
pub(crate) use rgss::extract_rgssad_title_image;
pub use srpg::{extract_srpg_static, is_srpg_dts_encrypted};
pub use tyrano::extract_tyrano_deep;
pub use wolf::{extract_wolf_static, inspect_wolf_archives, is_wolf_translatable_string};

#[cfg(test)]
pub(self) use common::is_clean_text_str;
#[cfg(test)]
pub(self) use renpy::parse_pickle_stream;
#[cfg(test)]
pub(self) use rgss::{extract_ruby_code_literals, rgss_xor_bytes};
#[cfg(test)]
pub(self) use wolf::wolf_decrypt_3pass;