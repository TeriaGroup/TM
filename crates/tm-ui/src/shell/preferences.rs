use super::{
    Shell,
    rows::{Field, TableState},
};
use serde::{Deserialize, Serialize};
const LEGACY_COLUMNS: [Field; 6] = [
    Field::Name,
    Field::Status,
    Field::Cpu,
    Field::Memory,
    Field::Disk,
    Field::Network,
];

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
struct Columns {
    #[serde(default)]
    view: super::workspace::Options,
    visible: Vec<Field>,
    sort: Field,
    descending: bool,
}
impl From<&TableState> for Columns {
    fn from(state: &TableState) -> Self {
        Self {
            view: state.view.clone(),
            visible: state.columns.clone(),
            sort: state.sort,
            descending: state.descending,
        }
    }
}
impl Columns {
    fn apply(&self, state: &mut TableState, details: bool) {
        let valid = |f: Field| !matches!(f,Field::Extra(i) if !details || i>=tm_windows::details::extra::Extra::COLUMNS.len());
        let mut visible = vec![Field::Name];
        for &field in &self.visible {
            if valid(field) && !visible.contains(&field) {
                visible.push(field);
            }
        }
        state.columns = visible;
        state.view = self.view.clone();
        let mut seen = std::collections::HashSet::new();
        state.view.widths.retain(|(k, w)| {
            valid(*k) && w.is_finite() && (48.0..=2000.0).contains(w) && seen.insert(*k)
        });
        state.sort = if valid(self.sort) && state.columns.contains(&self.sort) {
            self.sort
        } else {
            Field::Name
        };
        state.descending = state.sort == self.sort && self.descending;
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ShellPreferences {
    saved_queries: std::sync::Arc<Vec<super::library::Saved>>,
    #[serde(default)]
    layout_version: u8,
    navigation_open: Option<bool>,
    grouped: bool,
    processes: Columns,
    details: Columns,
}
impl Default for ShellPreferences {
    fn default() -> Self {
        Self {
            layout_version: 2,
            saved_queries: Default::default(),
            navigation_open: None,
            grouped: false,
            processes: (&TableState::new(false)).into(),
            details: (&TableState::new(true)).into(),
        }
    }
}
impl Shell {
    pub fn preferences(&self) -> ShellPreferences {
        ShellPreferences {
            layout_version: 2,
            saved_queries: self.library.saved.clone(),
            navigation_open: self.navigation_open,
            grouped: self.processes.grouped,
            processes: (&self.processes).into(),
            details: (&self.details).into(),
        }
    }
    pub fn apply_preferences(&mut self, prefs: &ShellPreferences) {
        self.library.load(&prefs.saved_queries);
        // Only migrate a complete match for the old generated defaults. A user's
        // explicit sorting, sidebar or column selection survives upgrades.
        let mut old = TableState::new(false);
        old.columns = LEGACY_COLUMNS.into();
        old.sort = Field::Name;
        old.descending = false;
        if prefs.layout_version == 0
            && prefs.navigation_open == Some(false)
            && prefs.grouped
            && prefs.processes == Columns::from(&old)
            && prefs.details == Columns::from(&TableState::new(true))
        {
            self.navigation_open = None;
            self.processes = TableState::new(false);
            self.details = TableState::new(true);
            return;
        }
        self.navigation_open = prefs.navigation_open;
        self.processes.grouped = prefs.grouped;
        prefs.processes.apply(&mut self.processes, false);
        if prefs.layout_version < 2 && prefs.processes.visible == LEGACY_COLUMNS {
            self.processes.columns = TableState::new(false).columns;
        }
        prefs.details.apply(&mut self.details, true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn previous_standard_process_columns_gain_gpu_once_without_resetting_user_choices() {
        let mut prefs = ShellPreferences::default();
        prefs.layout_version = 1;
        prefs.navigation_open = Some(true);
        prefs.processes.visible = LEGACY_COLUMNS.into();
        prefs.processes.sort = Field::Memory;
        prefs.details.visible = vec![Field::Name, Field::Publisher];
        let mut shell = Shell::default();
        shell.apply_preferences(&prefs);
        assert_eq!(
            shell.processes.columns,
            [
                Field::Name,
                Field::Status,
                Field::Cpu,
                Field::Memory,
                Field::Gpu,
                Field::GpuDedicated,
                Field::Disk,
                Field::Network
            ]
        );
        assert_eq!(shell.processes.sort, Field::Memory);
        assert_eq!(shell.navigation_open, Some(true));
        assert_eq!(shell.details.columns, [Field::Name, Field::Publisher]);
        shell.processes.columns = LEGACY_COLUMNS.into();
        let saved = shell.preferences();
        shell.apply_preferences(&saved);
        assert_eq!(
            shell.processes.columns, LEGACY_COLUMNS,
            "explicitly hidden columns stay hidden"
        );
        prefs.processes.visible = vec![Field::Name, Field::Disk, Field::GpuShared];
        shell.apply_preferences(&prefs);
        assert_eq!(shell.processes.columns, prefs.processes.visible);
    }
    #[test]
    fn settings_preserve_distinct_pages_and_keep_name_in_a_corrupted_column_list() {
        let mut s = Shell::default();
        s.details.columns = vec![Field::Pid, Field::Name, Field::Pid, Field::Publisher];
        s.processes.sort_by(Field::Memory);
        let json = serde_json::to_string(&s.preferences()).unwrap();
        let mut loaded = Shell::default();
        loaded.apply_preferences(&serde_json::from_str(&json).unwrap());
        assert_eq!(
            loaded.details.columns,
            [Field::Name, Field::Pid, Field::Publisher]
        );
        assert_eq!(loaded.processes.sort, Field::Memory);
        assert!(loaded.processes.descending);
        let legacy_empty = serde_json::from_str::<ShellPreferences>("{}").unwrap();
        loaded.apply_preferences(&legacy_empty);
        assert_eq!(loaded.preferences(), ShellPreferences::default());
    }
}
