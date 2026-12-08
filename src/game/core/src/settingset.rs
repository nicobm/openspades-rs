//! Port of `Sources/Core/SettingSet.*`.
//!
//! `SettingSet` groups settings used by a subsystem (for example the renderer
//! settings). A `Latch` item keeps its value until `ReloadAll`/`reload`, which
//! matches the original's listener-driven cache.

use std::sync::{Arc, Mutex};

use crate::settings::{self, SettingHandle};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemFlags {
    None,
    /// The value does not change until `ReloadAll` or `reload`.
    Latch,
}

impl ItemFlags {
    fn is_latch(self) -> bool {
        matches!(self, Self::Latch)
    }
}

#[derive(Debug, Clone, Default)]
struct Latched {
    string: String,
    float: f32,
    int: i32,
}

struct ItemInner {
    setting: SettingHandle,
    latched: Mutex<Latched>,
    flags: ItemFlags,
}

impl ItemInner {
    fn reload(&self) {
        let mut latched = self.latched.lock().unwrap();
        latched.string = self.setting.get_string();
        latched.float = self.setting.get_float();
        latched.int = self.setting.get_int();
    }
}

#[derive(Clone)]
pub struct ItemHandle {
    inner: Arc<ItemInner>,
}

impl ItemHandle {
    pub fn reload(&self) {
        self.inner.reload();
    }

    fn latched(&self) -> Latched {
        if !self.inner.flags.is_latch() {
            self.inner.reload();
        }
        self.inner.latched.lock().unwrap().clone()
    }

    pub fn get_string(&self) -> String {
        self.latched().string
    }

    pub fn get_float(&self) -> f32 {
        self.latched().float
    }

    pub fn get_int(&self) -> i32 {
        self.latched().int
    }

    pub fn get_bool(&self) -> bool {
        self.latched().int != 0
    }

    pub fn set_string(&self, value: impl Into<String>) {
        let value = value.into();
        self.inner.setting.set_string(value.clone());
        self.inner.latched.lock().unwrap().string = value;
    }

    pub fn set_int(&self, value: i32) {
        self.inner.setting.set_int(value);
        let mut latched = self.inner.latched.lock().unwrap();
        latched.int = value;
        latched.float = value as f32;
        latched.string = value.to_string();
    }

    pub fn set_float(&self, value: f32) {
        self.inner.setting.set_float(value);
        let mut latched = self.inner.latched.lock().unwrap();
        latched.float = value;
        latched.int = value as i32;
        latched.string = format!("{value:.6}");
    }

    pub fn flags(&self) -> ItemFlags {
        self.inner.flags
    }
}

#[derive(Default)]
pub struct SettingSet {
    items: Mutex<Vec<Arc<ItemInner>>>,
}

impl SettingSet {
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates and registers an item handle.
    pub fn item(&self, name: &str, flags: ItemFlags) -> ItemHandle {
        let setting = settings::setting(name);
        let inner = Arc::new(ItemInner {
            setting,
            latched: Mutex::new(Latched::default()),
            flags,
        });
        inner.reload();
        self.items.lock().unwrap().push(inner.clone());
        ItemHandle { inner }
    }

    /// Updates every latched item to the current setting value.
    pub fn reload_all(&self) {
        for item in self.items.lock().unwrap().iter() {
            item.reload();
        }
    }

    pub fn len(&self) -> usize {
        self.items.lock().unwrap().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unlatched_items_follow_the_setting() {
        let set = SettingSet::new();
        let item = set.item("settingset_test_unlatched", ItemFlags::None);
        item.set_int(1);
        assert_eq!(item.get_int(), 1);
        settings::setting("settingset_test_unlatched").set_int(7);
        assert_eq!(item.get_int(), 7);
    }

    #[test]
    fn latched_items_wait_for_reload() {
        let set = SettingSet::new();
        let item = set.item("settingset_test_latched", ItemFlags::Latch);
        item.set_int(1);
        settings::setting("settingset_test_latched").set_int(9);
        assert_eq!(item.get_int(), 1);
        item.reload();
        assert_eq!(item.get_int(), 9);
    }

    #[test]
    fn reload_all_updates_every_item() {
        let set = SettingSet::new();
        let a = set.item("settingset_test_a", ItemFlags::Latch);
        let b = set.item("settingset_test_b", ItemFlags::Latch);
        a.set_int(1);
        b.set_int(2);
        settings::setting("settingset_test_a").set_int(10);
        settings::setting("settingset_test_b").set_int(20);
        set.reload_all();
        assert_eq!(a.get_int(), 10);
        assert_eq!(b.get_int(), 20);
        assert_eq!(set.len(), 2);
    }

    #[test]
    fn setters_update_the_underlying_setting() {
        let set = SettingSet::new();
        let item = set.item("settingset_test_setter", ItemFlags::None);
        item.set_float(1.5);
        assert_eq!(settings::setting("settingset_test_setter").get_float(), 1.5);
        item.set_string("hello");
        assert_eq!(item.get_string(), "hello");
        assert!(item.get_bool() == false);
    }
}
