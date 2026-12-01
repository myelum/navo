use super::controls::Status;
use super::{Change, Field, NavoWindow, Section, section_of};
use crate::prelude::*;
use crate::settings::Value;

fn disables_terminal_module(change: &Change) -> bool {
    change.field == Field::ModuleTerminal
        && matches!(
            change.value,
            Value::Flag(false) | Value::Reset | Value::Unset
        )
}

impl NavoWindow {
    pub(super) fn set_from_sheet(
        &mut self,
        change: Change,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if disables_terminal_module(&change)
            && self.values.terminal_module_on()
            && self.has_running_terminal_sessions(cx)
        {
            self.select_setting(Field::ModuleTerminal.row(), window, cx);
            self.settings.confirming_terminal_off = true;
            self.settings.confirming_terminal_off_from_undo = false;
            cx.notify();
            return;
        }
        self.settings.confirming_terminal_off = false;
        self.settings.confirming_terminal_off_from_undo = false;
        let field = change.field;
        if self.apply_from_sheet(change, window, cx) {
            self.settings.upgrade.forget(field);
        }
    }

    pub(super) fn confirm_disable_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.settings.confirming_terminal_off = false;
        let from_undo = std::mem::take(&mut self.settings.confirming_terminal_off_from_undo);
        if from_undo && let Some(old) = self.settings.undo.pop() {
            let field = old.field;
            self.select_setting(field.row(), window, cx);
            self.change_setting(old, window, cx);
            self.settings.status = Some(Status::Undid(field));
        } else {
            let change = Change {
                field: Field::ModuleTerminal,
                value: Value::Flag(false),
            };
            if self.apply_from_sheet(change, window, cx) {
                self.settings.upgrade.forget(Field::ModuleTerminal);
            }
        }
        if section_of(self.settings.row) == Section::Terminal {
            self.settings.row = Field::ModuleTerminal.row();
        }
    }

    pub(super) fn cancel_disable_terminal(&mut self) {
        self.settings.confirming_terminal_off = false;
        self.settings.confirming_terminal_off_from_undo = false;
    }

    pub(super) fn apply_from_sheet(
        &mut self,
        change: Change,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.select_setting(change.field.row(), window, cx);
        let old = self.values.change_of(change.field);
        if old == change {
            return false;
        }
        self.settings.undo.push(old);
        let status = Status::of_change(change.field, &change.value);
        self.change_setting(change, window, cx);
        self.settings.status = Some(status);
        true
    }

    pub(super) fn undo_setting(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(old) = self.settings.undo.pop() else {
            return;
        };
        if disables_terminal_module(&old)
            && self.values.terminal_module_on()
            && self.has_running_terminal_sessions(cx)
        {
            self.settings.undo.push(old);
            self.select_setting(Field::ModuleTerminal.row(), window, cx);
            self.settings.confirming_terminal_off = true;
            self.settings.confirming_terminal_off_from_undo = true;
            return;
        }
        let field = old.field;
        self.select_setting(field.row(), window, cx);
        self.change_setting(old, window, cx);
        self.settings.status = Some(Status::Undid(field));
    }
}
