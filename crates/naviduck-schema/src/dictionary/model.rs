//! Neutral render model consumed by the shared HTML dictionary renderer.

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BulletItem {
    pub label: Option<String>,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DictionaryBlock {
    Table {
        heading: String,
        headers: Vec<String>,
        rows: Vec<Vec<String>>,
        mono_cols: Vec<bool>,
    },
    Bullets {
        heading: String,
        items: Vec<BulletItem>,
    },
    CodeBlock {
        heading: Option<String>,
        text: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DictionarySection {
    pub anchor_id: String,
    /// When set, consecutive sections sharing the same `group_heading` are wrapped inside a
    /// `<section class="schema-group">` element with an `<h2>` title.
    pub group_heading: Option<String>,
    pub breadcrumb_prefix: Option<String>,
    pub title: String,
    pub toc_label: String,
    pub toc_kind: String,
    pub badges: Vec<String>,
    pub comment: Option<String>,
    pub blocks: Vec<DictionaryBlock>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DictionaryRenderModel {
    pub dictionary_title: String,
    pub cover_meta_line: Option<String>,
    pub default_introduction: String,
    pub sections: Vec<DictionarySection>,
    pub warnings: Vec<String>,
}

/// Deterministic 64-bit FNV-1a hash for generating stable HTML anchor IDs across runs.
pub fn stable_fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}
