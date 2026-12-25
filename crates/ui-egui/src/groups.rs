//! The groups of the details list (specs/functions.md *Group by*): what
//! their headers say and the entries that choose what the list is grouped
//! by.

use ext::t;
use model::{Column, DateBand, Group, GroupKey, SizeBand, ViewMode};

use crate::menus;
use crate::shell::{PaneCx, Request};

/// What a list can be grouped by, in the order of the menu.
const BY: [Column; 5] = [
    Column::Name,
    Column::Size,
    Column::Created,
    Column::Modified,
    Column::Type,
];

/// What the header of `group` says before the number of its entries.
pub(crate) fn label(group: &Group) -> String {
    match &group.key {
        GroupKey::Folders => t!("pane-type-folders"),
        GroupKey::NoLetter => "#".to_owned(),
        GroupKey::Letter(letter) => letter.to_string(),
        GroupKey::Size(band) => match band {
            SizeBand::Empty => t!("group-size-empty"),
            SizeBand::Tiny => t!("group-size-tiny"),
            SizeBand::Small => t!("group-size-small"),
            SizeBand::Medium => t!("group-size-medium"),
            SizeBand::Large => t!("group-size-large"),
            SizeBand::Huge => t!("group-size-huge"),
        },
        GroupKey::Date(band) => match band {
            DateBand::Today => t!("group-date-today"),
            DateBand::Yesterday => t!("group-date-yesterday"),
            DateBand::ThisWeek => t!("group-date-week"),
            DateBand::ThisMonth => t!("group-date-month"),
            DateBand::Earlier => t!("group-date-earlier"),
        },
        GroupKey::Type(name) => crate::format::type_label(name.clone()),
        GroupKey::Unknown => t!("group-unknown"),
    }
}

/// Why a list cannot be grouped in this view.
pub(crate) fn why_not(view: ViewMode) -> Option<String> {
    (view != ViewMode::Details).then(|| t!("group-details-only"))
}

/// The *Group by* submenu of the view options: *None* and what a list can
/// be grouped by, the current one ticked; greyed with the reason in a view
/// without groups.
pub(crate) fn submenu(ui: &mut egui::Ui, cx: &mut PaneCx<'_>) {
    let title = t!("group-by");
    let icon = Some(crate::icons::GROUP);
    if let Some(reason) = why_not(cx.tab.view) {
        menus::greyed_item(ui, icon, &title, &reason);
        return;
    }
    menus::submenu(ui, icon, &title, |ui| {
        for by in std::iter::once(None).chain(BY.map(Some)) {
            let label = match by {
                Some(Column::Name) => t!("group-by-name"),
                Some(Column::Size) => t!("group-by-size"),
                Some(Column::Created) => t!("group-by-created"),
                Some(Column::Modified) => t!("group-by-modified"),
                Some(Column::Type) => t!("group-by-type"),
                _ => t!("group-by-none"),
            };
            if menus::check_item(ui, &label, cx.tab.group == by).clicked() {
                cx.requests.push(Request::Command(app::Command::GroupBy {
                    pane: cx.pane,
                    by,
                }));
                ui.close();
            }
        }
    });
}
