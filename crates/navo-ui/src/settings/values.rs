mod copy;

use gpui_kit::SharedString;
use navo_core::Tiles;
use navo_fs::CopyMode;
use navo_store::{AltF7Opens, ChromeTexture};

use super::fields::{Control, FIELDS, Field, FieldSpec, PRESETS};
use super::git_page::AUTO as AUTO_TOOL;
use super::git_values::DEFAULT_FETCH_MINUTES;
use crate::app_menu::{QuickSettings, Setting};
use crate::browser::{DropConfirm, SizeMode};
use crate::file_list::{RightButton, SortBy, SortKey};
use crate::modifier_hints::HintsMode;
use crate::tokens::{ColorTheme, Density, SyntaxTheme, ThemeChoice};

const THEME_ORDER: [ThemeChoice; 3] = [ThemeChoice::System, ThemeChoice::Light, ThemeChoice::Dark];
const DENSITY_ORDER: [Density; 3] = [Density::Compact, Density::Normal, Density::Comfortable];
const HINTS_ORDER: [HintsMode; 3] = [HintsMode::Off, HintsMode::Fkeys, HintsMode::All];
const SORT_ORDER: [SortBy; 4] = [SortBy::Name, SortBy::Size, SortBy::Date, SortBy::Ext];
const COPY_ORDER: [CopyMode; 2] = [CopyMode::Auto, CopyMode::Standard];
const DROP_CONFIRM_ORDER: [DropConfirm; 3] =
    [DropConfirm::Never, DropConfirm::Moves, DropConfirm::Always];
const RIGHT_BUTTON_ORDER: [RightButton; 2] = [RightButton::TotalCommander, RightButton::Windows];
const SIZE_ORDER: [SizeMode; 2] = [SizeMode::Apparent, SizeMode::OnDisk];
const SHOWN: usize = 0;
const HIDDEN: usize = 1;
const CLASSIC_FIND: usize = 1;

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Value {
    Flag(bool),
    Pick(usize),
    Text(SharedString),
    Number(i64),
    Unset,
    Reset,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Change {
    pub field: Field,
    pub value: Value,
}

impl Change {
    pub fn key(&self) -> &'static str {
        self.field.spec().key
    }

    pub fn theme(theme: ThemeChoice) -> Self {
        Self::pick(Field::Theme, &THEME_ORDER, &theme)
    }

    pub fn color_theme(theme: ColorTheme) -> Self {
        Self::pick(Field::ColorTheme, &ColorTheme::ALL, &theme)
    }

    /// Builds a change setting `appearance.chrome-texture`.
    pub fn chrome_texture(texture: ChromeTexture) -> Self {
        Self::pick(Field::ChromeTexture, &ChromeTexture::ALL, &texture)
    }

    pub fn density(density: Density) -> Self {
        Self::pick(Field::Density, &DENSITY_ORDER, &density)
    }

    pub fn syntax_theme(theme: SyntaxTheme) -> Self {
        Self::pick(Field::TextSyntaxTheme, &SyntaxTheme::ALL, &theme)
    }

    pub fn modifier_hints(hints: HintsMode) -> Self {
        Self::pick(Field::ModifierHints, &HINTS_ORDER, &hints)
    }

    pub fn show_hidden(shown: bool) -> Self {
        Self {
            field: Field::HiddenFiles,
            value: Value::Pick(if shown { SHOWN } else { HIDDEN }),
        }
    }

    pub fn reset(field: Field) -> Self {
        Self {
            field,
            value: Value::Reset,
        }
    }

    pub fn text(field: Field, text: impl Into<SharedString>) -> Self {
        Self {
            field,
            value: Value::Text(text.into()),
        }
    }

    fn pick<T: PartialEq>(field: Field, order: &[T], wanted: &T) -> Self {
        let index = order.iter().position(|item| item == wanted).unwrap_or(0);
        Self {
            field,
            value: Value::Pick(index),
        }
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Values {
    values: Vec<Value>,
    changed: Vec<bool>,
    layouts: Vec<(SharedString, Tiles)>,
}

fn default_of(spec: &FieldSpec) -> Value {
    let text = |text: &'static str| Value::Text(SharedString::new_static(text));
    match spec.field {
        Field::Density | Field::ChromeTexture => Value::Pick(1),
        Field::LightTheme => text("Navo Light"),
        Field::DarkTheme => text("Navo Dark"),
        Field::Font => text("Inter"),
        Field::FontSize => Value::Number(13),
        Field::GitFetchMinutes => Value::Number(DEFAULT_FETCH_MINUTES),
        Field::RetentionDays => Value::Number(3),
        Field::RetentionCapMib => Value::Number(1024),
        Field::RetentionMinFreeMib => Value::Number(256),
        Field::UiScale => Value::Number(100),
        Field::ModifierHints => Value::Pick(2),
        Field::ModifierHintsDelay => Value::Number(400),
        Field::TerminalFont => text(navo_store::Terminal::DEFAULT_FONT),
        Field::TerminalFontSize => Value::Number(13),
        Field::TerminalLineHeight => Value::Pick(2),
        Field::TerminalPadding => Value::Number(8),
        Field::TerminalDrawerHeight => Value::Number(40),
        Field::TerminalSideWidth => Value::Number(440),
        Field::TerminalOpacity => Value::Number(100),
        Field::TerminalScrollback => Value::Number(10_000),
        Field::TerminalBell => Value::Pick(1),
        Field::FoldersFirst
        | Field::ModuleAutomotive
        | Field::TerminalBlink
        | Field::TerminalKeepReadable
        | Field::TerminalCtrlCCopies
        | Field::TerminalPromptMarks
        | Field::SpaceMeasuresFolders
        | Field::TextLineNumbers
        | Field::MarkdownPreviewSplit
        | Field::PreviewTypeBars
        | Field::PreviewLargestFiles
        | Field::SearchRemember
        | Field::GitBadges
        | Field::RetainDeletes
        | Field::RetainOverwrites
        | Field::ClipboardOn
        | Field::ClipboardRecord
        | Field::CheckUpdates
        | Field::CompareRespectGitignore => Value::Flag(true),
        Field::CompareBudgetMib => Value::Number(1024),
        Field::SearchExclude => text("$Recycle.Bin, System Volume Information"),
        Field::SummonKey => text("Win+Alt+N"),
        Field::ClipboardKey => text("Win+Alt+V"),
        Field::WindowFkeyBar
        | Field::WindowButtonBar
        | Field::WindowButtonBarNames
        | Field::WindowTabsWithOne
        | Field::WindowExtColumn => Value::Flag(false),
        field if field.is_window_part() => Value::Flag(true),
        _ => match spec.control {
            Control::Choices(..) => Value::Pick(0),
            Control::Toggle => Value::Flag(false),
            Control::Text => text(""),
            Control::Number => Value::Number(0),
            Control::Tool => text(AUTO_TOOL),
        },
    }
}

impl Default for Values {
    fn default() -> Self {
        Self::from_fn(default_of)
    }
}

impl Values {
    pub fn from_fn(mut value_of: impl FnMut(&FieldSpec) -> Value) -> Self {
        let values: Vec<Value> = FIELDS.iter().map(&mut value_of).collect();
        let changed = FIELDS
            .iter()
            .zip(&values)
            .map(|(spec, value)| *value != default_of(spec))
            .collect();
        Self {
            values,
            changed,
            layouts: Vec::new(),
        }
    }

    #[must_use]
    pub fn with_layout_presets<'a>(
        mut self,
        presets: impl IntoIterator<Item = (&'a str, &'a str)>,
    ) -> Self {
        self.layouts = presets
            .into_iter()
            .filter_map(|(name, tiles)| match Tiles::parse(tiles) {
                Ok(tiles) => Some((SharedString::from(name.to_owned()), tiles)),
                Err(error) => {
                    tracing::warn!(preset = name, %error, "layout preset skipped");
                    None
                }
            })
            .collect();
        self
    }

    pub fn layout_presets(&self) -> &[(SharedString, Tiles)] {
        &self.layouts
    }

    #[must_use]
    pub fn marked(mut self, is_users: impl Fn(&FieldSpec) -> bool) -> Self {
        self.changed = FIELDS.iter().map(is_users).collect();
        self
    }

    pub fn is_changed(&self, field: Field) -> bool {
        self.changed[field.index()]
    }

    pub fn changed_count(&self) -> usize {
        self.changed
            .iter()
            .filter(|is_changed| **is_changed)
            .count()
    }

    pub fn get(&self, field: Field) -> &Value {
        &self.values[field.index()]
    }

    #[must_use]
    pub fn with(&self, change: &Change) -> Self {
        let mut values = self.clone();
        let default = default_of(change.field.spec());
        let value = match &change.value {
            Value::Unset | Value::Reset => default.clone(),
            value => value.clone(),
        };
        values.changed[change.field.index()] = value != default;
        values.values[change.field.index()] = value;
        values
    }

    pub fn change_of(&self, field: Field) -> Change {
        Change {
            field,
            value: self.get(field).clone(),
        }
    }

    pub(super) fn toml_of(&self, field: Field) -> &'static str {
        match (self.get(field), field.spec().control) {
            (Value::Pick(at), Control::Choices(options, _)) => {
                options.get(*at).map_or("", |option| option.toml)
            }
            _ => "",
        }
    }

    fn pick(&self, field: Field) -> usize {
        match self.get(field) {
            Value::Pick(index) => *index,
            _ => 0,
        }
    }

    pub fn theme(&self) -> ThemeChoice {
        THEME_ORDER
            .get(self.pick(Field::Theme))
            .copied()
            .unwrap_or_default()
    }

    pub fn color_theme(&self) -> ColorTheme {
        ColorTheme::ALL
            .get(self.pick(Field::ColorTheme))
            .copied()
            .unwrap_or_default()
    }

    /// Returns the stored chrome texture strength (`appearance.chrome-texture`).
    pub fn chrome_texture(&self) -> ChromeTexture {
        ChromeTexture::ALL
            .get(self.pick(Field::ChromeTexture))
            .copied()
            .unwrap_or_default()
    }

    pub fn density(&self) -> Density {
        DENSITY_ORDER
            .get(self.pick(Field::Density))
            .copied()
            .unwrap_or_default()
    }

    pub fn syntax_theme(&self) -> SyntaxTheme {
        SyntaxTheme::ALL
            .get(self.pick(Field::TextSyntaxTheme))
            .copied()
            .unwrap_or_default()
    }

    pub fn modifier_hints(&self) -> HintsMode {
        HINTS_ORDER
            .get(self.pick(Field::ModifierHints))
            .copied()
            .unwrap_or_default()
    }

    pub fn modifier_hints_delay_ms(&self) -> i64 {
        match self.get(Field::ModifierHintsDelay) {
            Value::Number(ms) => *ms,
            _ => 400,
        }
    }

    pub fn size_mode(&self) -> SizeMode {
        SIZE_ORDER
            .get(self.pick(Field::SizeMode))
            .copied()
            .unwrap_or_default()
    }

    pub fn drop_confirm(&self) -> DropConfirm {
        DROP_CONFIRM_ORDER
            .get(self.pick(Field::DropConfirm))
            .copied()
            .unwrap_or_default()
    }

    pub fn right_button(&self) -> RightButton {
        RIGHT_BUTTON_ORDER
            .get(self.pick(Field::RightButton))
            .copied()
            .unwrap_or_default()
    }

    pub fn show_hidden(&self) -> bool {
        self.pick(Field::HiddenFiles) == SHOWN
    }

    /// What Alt+F7 opens: the command palette's find mode or the classic Find dialog.
    pub fn alt_f7_opens(&self) -> AltF7Opens {
        if self.pick(Field::SearchAltF7Opens) == CLASSIC_FIND {
            AltF7Opens::Classic
        } else {
            AltF7Opens::Palette
        }
    }

    pub fn flag(&self, field: Field) -> bool {
        matches!(self.get(field), Value::Flag(true))
    }

    pub fn show_system(&self) -> bool {
        self.flag(Field::ShowSystem)
    }

    pub fn keeps_in_tray(&self) -> bool {
        self.flag(Field::KeepInTray)
    }

    pub fn summon_key(&self) -> &str {
        match self.get(Field::SummonKey) {
            Value::Text(text) => text,
            _ => "",
        }
    }

    pub(super) fn text_of(&self, field: Field) -> &str {
        match self.get(field) {
            Value::Text(text) => text,
            _ => "",
        }
    }

    pub fn folders_first(&self) -> bool {
        self.flag(Field::FoldersFirst)
    }

    pub fn sort_key(&self) -> SortKey {
        SortKey {
            by: SORT_ORDER
                .get(self.pick(Field::Sort))
                .copied()
                .unwrap_or_default(),
            descending: self.flag(Field::SortDescending),
        }
    }

    pub fn space_measures_folders(&self) -> bool {
        self.flag(Field::SpaceMeasuresFolders)
    }

    pub fn patterns_select_folders(&self) -> bool {
        self.flag(Field::PatternsSelectFolders)
    }

    pub fn copy_mode(&self) -> CopyMode {
        COPY_ORDER
            .get(self.pick(Field::CopyMode))
            .copied()
            .unwrap_or_default()
    }

    pub fn terminal_provider(&self) -> &'static str {
        let field = Field::TerminalProvider;
        match (self.get(field), field.spec().control) {
            (Value::Pick(at), Control::Choices(options, _)) => {
                options.get(*at).map_or("system", |option| option.toml)
            }
            _ => "system",
        }
    }

    /// Returns whether the optional automotive and embedded viewers module is enabled
    /// (`[modules] automotive`).
    pub fn automotive_module_on(&self) -> bool {
        self.flag(Field::ModuleAutomotive)
    }

    /// Returns whether the optional built-in terminal module is enabled (`[modules] terminal`).
    pub fn terminal_module_on(&self) -> bool {
        self.flag(Field::ModuleTerminal)
    }

    /// Returns the saved terminal drawer height percentage, clamped to `10..=90` (default `40`).
    pub fn terminal_drawer_height(&self) -> u16 {
        match self.get(Field::TerminalDrawerHeight) {
            Value::Number(value) => u16::try_from((*value).clamp(10, 90)).unwrap_or(40),
            _ => 40,
        }
    }

    /// Returns the saved terminal side-panel width in logical pixels, clamped to `240..=1200`.
    pub fn terminal_side_width(&self) -> u16 {
        match self.get(Field::TerminalSideWidth) {
            Value::Number(value) => u16::try_from((*value).clamp(240, 1200)).unwrap_or(440),
            _ => 440,
        }
    }

    /// Returns the pop-out terminal window opacity percentage, clamped to `30..=100` (default `100`).
    pub fn terminal_opacity(&self) -> u16 {
        match self.get(Field::TerminalOpacity) {
            Value::Number(value) => u16::try_from((*value).clamp(30, 100)).unwrap_or(100),
            _ => 100,
        }
    }

    /// Returns the configured built-in terminal shell (`""` means first detected shell).
    pub fn terminal_shell(&self) -> &str {
        match self.get(Field::TerminalShell) {
            Value::Text(text) => text.as_ref(),
            _ => "",
        }
    }

    /// Returns whether dragging a selection in the built-in terminal copies automatically.
    pub fn terminal_copy_on_select(&self) -> bool {
        self.flag(Field::TerminalCopyOnSelect)
    }

    /// Returns whether `Ctrl+C` copies an active terminal selection instead of sending `0x03`.
    pub fn terminal_ctrl_c_copies(&self) -> bool {
        self.flag(Field::TerminalCtrlCCopies)
    }

    /// Returns whether command marks from shell integration are shown in the terminal.
    pub fn terminal_prompt_marks(&self) -> bool {
        self.flag(Field::TerminalPromptMarks)
    }

    pub fn editor_path(&self) -> Option<String> {
        match self.get(Field::EditorPath) {
            Value::Text(text) if !text.is_empty() => Some(text.to_string()),
            _ => None,
        }
    }

    pub fn is_shown(&self, preset: Option<Field>, part: Field) -> bool {
        let Some(preset) = preset else {
            return self.flag(part);
        };
        match PRESETS.get(self.pick(preset)) {
            Some(preset) if preset.toml == "rich" => true,
            Some(preset) if preset.toml == "custom" => self.flag(part),
            _ => false,
        }
    }

    pub fn opens_inspector(&self) -> bool {
        self.is_shown(Some(Field::AutomotivePreset), Field::AutomotiveInspector)
    }

    pub fn module_prefixes(&self) -> Vec<String> {
        match self.get(Field::AutomotiveModules) {
            Value::Text(text) => text
                .split(',')
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .map(str::to_owned)
                .collect(),
            _ => Vec::new(),
        }
    }

    pub fn quick(&self) -> QuickSettings {
        QuickSettings {
            theme: self.theme(),
            density: self.density(),
            show_hidden: self.show_hidden(),
        }
    }

    pub fn toggled(&self, setting: Setting) -> Change {
        let toggled = self.quick().toggled(setting);
        match setting {
            Setting::Theme => Change::theme(toggled.theme),
            Setting::Density => Change::density(toggled.density),
            Setting::HiddenFiles => Change::show_hidden(toggled.show_hidden),
        }
    }
}
