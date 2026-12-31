//! Custom `@property` ordering declarations and value comparison.
//!
//! Notes may carry arbitrary `key="value"` properties next to `collection` and
//! `tag`. By default two values compare numerically when both parse as
//! numbers and lexicographically otherwise. A vault can declare explicit
//! orders for enumerated properties in `<vault>/.notee-properties.json`:
//! each list runs from small to large, so the last value is the greatest.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::NoteeError;
use crate::language::{diagnostics, localized, Language};

pub const PROPERTIES_FILE: &str = ".notee-properties.json";
pub const PROPERTIES_FORMAT_VERSION: u32 = 1;

/// Built-in keys with their own `@property` / `@query` meaning. Custom
/// property names must not reuse them.
pub const RESERVED_PROPERTY_KEYS: &[&str] = &["collection", "tag", "sort"];

/// Per-property ordered value lists (small to large).
pub type PropertyOrders = BTreeMap<String, Vec<String>>;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(deny_unknown_fields)]
pub struct PropertyConfig {
    #[serde(default)]
    pub version: u32,
    #[serde(default)]
    pub orders: PropertyOrders,
}

pub fn properties_path(root: &Path) -> PathBuf {
    root.join(PROPERTIES_FILE)
}

/// Custom property keys are ASCII identifiers; a trailing `-` is allowed so
/// keys like `due-date` work.
pub fn is_valid_property_key(key: &str) -> bool {
    let mut chars = key.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

pub fn is_reserved_property_key(key: &str) -> bool {
    RESERVED_PROPERTY_KEYS.contains(&key)
}

/// Read and validate `<vault>/.notee-properties.json`.
///
/// A missing file means "no explicit orders". A corrupt file, invalid key,
/// duplicate value or newer format version is reported instead of being
/// silently discarded.
pub fn load_property_config(root: &Path) -> Result<PropertyConfig, NoteeError> {
    let path = properties_path(root);
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(source) if source.kind() == std::io::ErrorKind::NotFound => {
            return Ok(PropertyConfig::default())
        }
        Err(source) => return Err(NoteeError::io(PROPERTIES_FILE, source)),
    };
    let language = diagnostics(Language::Chinese);
    let config: PropertyConfig = serde_json::from_slice(&bytes).map_err(|error| {
        NoteeError::Invalid(localized!(
            language,
            "属性顺序清单 {PROPERTIES_FILE} 损坏：{error}",
            "Corrupt property order file {PROPERTIES_FILE}: {error}"
        ))
    })?;
    if config.version > PROPERTIES_FORMAT_VERSION {
        return Err(NoteeError::Invalid(localized!(
            language,
            "属性顺序清单 {PROPERTIES_FILE} 版本 {} 太新（当前支持 {}）",
            "Property order file {PROPERTIES_FILE} version {} is too new (supported version: {})",
            config.version,
            PROPERTIES_FORMAT_VERSION
        )));
    }
    for (key, values) in &config.orders {
        if !is_valid_property_key(key) {
            return Err(NoteeError::Invalid(localized!(
                language,
                "属性顺序清单 {PROPERTIES_FILE} 中属性名 `{key}` 非法（需 ASCII 标识符：字母或 _ 开头，后接字母/数字/_/-）",
                "Invalid property name `{key}` in {PROPERTIES_FILE} (start with an ASCII letter or _, followed by ASCII letters, digits, _ or -)"
            )));
        }
        if is_reserved_property_key(key) {
            return Err(NoteeError::Invalid(localized!(
                language,
                "属性顺序清单 {PROPERTIES_FILE} 不能给内置键 `{key}` 声明顺序",
                "Cannot set an order for built-in key `{key}` in {PROPERTIES_FILE}"
            )));
        }
        if values.is_empty() {
            return Err(NoteeError::Invalid(localized!(
                language,
                "属性顺序清单 {PROPERTIES_FILE} 中 `{key}` 的顺序列表为空",
                "Empty order for `{key}` in {PROPERTIES_FILE}"
            )));
        }
        let mut seen = BTreeSet::new();
        for value in values {
            if !seen.insert(value.as_str()) {
                return Err(NoteeError::Invalid(localized!(
                    language,
                    "属性顺序清单 {PROPERTIES_FILE} 中 `{key}` 的顺序列表有重复值 `{value}`",
                    "Duplicate value `{value}` in the order for `{key}` in {PROPERTIES_FILE}"
                )));
            }
        }
    }
    Ok(config)
}

/// Compare two property values.
///
/// With a declared order, known values compare by their position and unknown
/// values sort after every declared value. Without an order (or when neither
/// side is declared) both sides compare numerically if both parse as numbers,
/// otherwise lexicographically.
pub fn compare_property_values(left: &str, right: &str, order: Option<&[String]>) -> Ordering {
    if let Some(order) = order {
        let left_rank = order.iter().position(|value| value == left);
        let right_rank = order.iter().position(|value| value == right);
        match (left_rank, right_rank) {
            (Some(a), Some(b)) => return a.cmp(&b),
            (Some(_), None) => return Ordering::Less,
            (None, Some(_)) => return Ordering::Greater,
            (None, None) => {}
        }
    }
    match (left.parse::<f64>(), right.parse::<f64>()) {
        (Ok(a), Ok(b)) => a.total_cmp(&b),
        _ => left.cmp(right),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn missing_config_means_no_order() {
        let dir = tempdir().unwrap();
        let config = load_property_config(dir.path()).unwrap();
        assert_eq!(config, PropertyConfig::default());
        assert!(!properties_path(dir.path()).exists());
    }

    #[test]
    fn declared_orders_are_small_to_large_and_unknowns_sort_after() {
        let dir = tempdir().unwrap();
        fs::write(
            properties_path(dir.path()),
            r#"{"version": 1, "orders": {"priority": ["P3", "P2", "P1"]}}"#,
        )
        .unwrap();
        let config = load_property_config(dir.path()).unwrap();
        let order = config.orders.get("priority").unwrap();
        assert_eq!(
            compare_property_values("P2", "P1", Some(order)),
            Ordering::Less
        );
        assert_eq!(
            compare_property_values("P1", "P1", Some(order)),
            Ordering::Equal
        );
        assert_eq!(
            compare_property_values("P1", "P2", Some(order)),
            Ordering::Greater
        );
        // Unlisted values sort after every listed value.
        assert_eq!(
            compare_property_values("P1", "P0", Some(order)),
            Ordering::Less
        );
        assert_eq!(
            compare_property_values("P0", "P9", Some(order)),
            Ordering::Less
        );
    }

    #[test]
    fn numeric_comparison_wins_for_undeclared_properties() {
        assert_eq!(compare_property_values("2", "10", None), Ordering::Less);
        assert_eq!(compare_property_values("010", "10", None), Ordering::Equal);
        assert_eq!(
            compare_property_values("2026-12-01", "2027-01-01", None),
            Ordering::Less
        );
        assert_eq!(
            compare_property_values("todo", "doing", None),
            Ordering::Greater
        );
    }

    #[test]
    fn rejects_corrupt_newer_or_invalid_configs() {
        let dir = tempdir().unwrap();
        let root = dir.path();
        fs::write(properties_path(root), "{not json").unwrap();
        assert!(matches!(
            load_property_config(root),
            Err(NoteeError::Invalid(message)) if message.contains("损坏")
        ));

        fs::write(properties_path(root), r#"{"version": 2, "orders": {}}"#).unwrap();
        assert!(matches!(
            load_property_config(root),
            Err(NoteeError::Invalid(message)) if message.contains("太新")
        ));

        fs::write(properties_path(root), r#"{"version": 1, "order": {}}"#).unwrap();
        assert!(load_property_config(root).is_err());

        fs::write(
            properties_path(root),
            r#"{"version": 1, "orders": {"collection": ["a"]}}"#,
        )
        .unwrap();
        assert!(matches!(
            load_property_config(root),
            Err(NoteeError::Invalid(message)) if message.contains("内置键")
        ));

        fs::write(
            properties_path(root),
            r#"{"version": 1, "orders": {"priority": ["P1", "P1"]}}"#,
        )
        .unwrap();
        assert!(matches!(
            load_property_config(root),
            Err(NoteeError::Invalid(message)) if message.contains("重复")
        ));

        fs::write(
            properties_path(root),
            r#"{"version": 1, "orders": {"priority": []}}"#,
        )
        .unwrap();
        assert!(matches!(
            load_property_config(root),
            Err(NoteeError::Invalid(message)) if message.contains("为空")
        ));

        fs::write(
            properties_path(root),
            r#"{"version": 1, "orders": {"bad key": ["a"]}}"#,
        )
        .unwrap();
        assert!(matches!(
            load_property_config(root),
            Err(NoteeError::Invalid(message)) if message.contains("非法")
        ));
    }
}
