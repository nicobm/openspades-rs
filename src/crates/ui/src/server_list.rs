//! Server browser data model.
//!
//! This is intentionally data-only: no networking, DNS, polling or drawing.
//! The client fills entries from whatever transport it uses and the UI reads
//! them here.

/// One server row.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ServerEntry {
    /// `host:port` address used to connect.
    pub address: String,
    pub name: String,
    pub players: u32,
    pub max_players: u32,
    pub ping: u32,
    pub favorite: bool,
}

impl ServerEntry {
    pub fn new(
        address: impl Into<String>,
        name: impl Into<String>,
        players: u32,
        max_players: u32,
        ping: u32,
    ) -> Self {
        Self {
            address: address.into(),
            name: name.into(),
            players,
            max_players,
            ping,
            favorite: false,
        }
    }

    pub fn with_favorite(mut self, favorite: bool) -> Self {
        self.favorite = favorite;
        self
    }

    /// `players/max_players` for a browser row.
    pub fn player_text(&self) -> String {
        format!("{}/{}", self.players, self.max_players)
    }
}

/// A collection of server entries with a retained selection.
#[derive(Debug, Clone, Default)]
pub struct ServerList {
    entries: Vec<ServerEntry>,
    selected: usize,
}

impl ServerList {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn from_entries(entries: Vec<ServerEntry>) -> Self {
        let mut list = Self {
            entries,
            selected: 0,
        };
        list.clamp_selection();
        list
    }

    pub fn entries(&self) -> &[ServerEntry] {
        &self.entries
    }

    pub fn entries_mut(&mut self) -> &mut [ServerEntry] {
        &mut self.entries
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn get(&self, index: usize) -> Option<&ServerEntry> {
        self.entries.get(index)
    }

    pub fn get_mut(&mut self, index: usize) -> Option<&mut ServerEntry> {
        self.entries.get_mut(index)
    }

    pub fn add(&mut self, entry: ServerEntry) {
        self.entries.push(entry);
    }

    /// Removes an entry, returning it when the index was valid.
    pub fn remove(&mut self, index: usize) -> Option<ServerEntry> {
        if index >= self.entries.len() {
            return None;
        }
        let entry = self.entries.remove(index);
        self.clamp_selection();
        Some(entry)
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.selected = 0;
    }

    /// Index of the selected row. Always a valid index while the list is
    /// non-empty.
    pub fn selected_index(&self) -> usize {
        self.selected
    }

    pub fn selected(&self) -> Option<&ServerEntry> {
        self.entries.get(self.selected)
    }

    pub fn selected_mut(&mut self) -> Option<&mut ServerEntry> {
        self.entries.get_mut(self.selected)
    }

    /// Selects a row. Returns `false` for an out-of-range index.
    pub fn select(&mut self, index: usize) -> bool {
        if index < self.entries.len() {
            self.selected = index;
            true
        } else {
            false
        }
    }

    pub fn select_next(&mut self) -> bool {
        if self.entries.is_empty() {
            return false;
        }
        self.selected = (self.selected + 1) % self.entries.len();
        true
    }

    pub fn select_previous(&mut self) -> bool {
        if self.entries.is_empty() {
            return false;
        }
        self.selected = if self.selected == 0 {
            self.entries.len() - 1
        } else {
            self.selected - 1
        };
        true
    }

    /// Toggles the favorite flag of the selected row.
    pub fn toggle_favorite(&mut self) -> bool {
        let Some(entry) = self.selected_mut() else {
            return false;
        };
        entry.favorite = !entry.favorite;
        entry.favorite
    }

    /// Finds an entry by exact address.
    pub fn find_by_address(&self, address: &str) -> Option<usize> {
        self.entries
            .iter()
            .position(|entry| entry.address == address)
    }

    /// Case-insensitive substring search over server name and address.
    pub fn filter(&self, query: &str) -> Vec<&ServerEntry> {
        let query = query.trim().to_ascii_lowercase();
        self.entries
            .iter()
            .filter(|entry| {
                query.is_empty()
                    || entry.name.to_ascii_lowercase().contains(&query)
                    || entry.address.to_ascii_lowercase().contains(&query)
            })
            .collect()
    }

    /// Sorts by name, then keeps the selection on the same entry when possible.
    pub fn sort_by_name(&mut self) {
        self.sort_by(|left, right| left.name.cmp(&right.name));
    }

    /// Sorts by player count descending.
    pub fn sort_by_players(&mut self) {
        self.sort_by(|left, right| {
            right
                .players
                .cmp(&left.players)
                .then_with(|| left.name.cmp(&right.name))
        });
    }

    /// Sorts by ping ascending, with unknown/large pings last.
    pub fn sort_by_ping(&mut self) {
        self.sort_by(|left, right| {
            left.ping
                .cmp(&right.ping)
                .then_with(|| left.name.cmp(&right.name))
        });
    }

    /// Moves favorites to the top while preserving their relative order.
    pub fn favorites_first(&mut self) {
        self.entries.sort_by_key(|entry| !entry.favorite);
    }

    fn sort_by<F>(&mut self, compare: F)
    where
        F: FnMut(&ServerEntry, &ServerEntry) -> std::cmp::Ordering,
    {
        let selected_address = self
            .selected()
            .map(|entry| entry.address.clone())
            .filter(|address| !address.is_empty());
        self.entries.sort_by(compare);
        if let Some(address) = selected_address
            && let Some(index) = self.find_by_address(&address)
        {
            self.selected = index;
            return;
        }
        self.clamp_selection();
    }

    fn clamp_selection(&mut self) {
        if self.entries.is_empty() {
            self.selected = 0;
        } else if self.selected >= self.entries.len() {
            self.selected = self.entries.len() - 1;
        }
    }
}
