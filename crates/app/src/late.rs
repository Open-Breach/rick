//! Extensions that come after the start (specs/plugin-boundary.md §9).
//!
//! What an extension registers is put where the application looks for it
//! by the same code at the start and later: its providers are mounted, its
//! views and its connections' sections handed to the `rick://` provider
//! ([`Mark::serve`]), and its actions and schemes noted as its own
//! ([`Mark::own`]). [`App::extension_arrived`] does this while the
//! application runs, and brings what is already shown in line: the open
//! folders get the new badges and cells, a preview nothing claimed is
//! opened again, the side panel lists the new roots.
//!
//! A tab at a place of a plugin that is still being loaded ([`Awaited`])
//! waits for it: it has no listing, so it shows its loading state, and it
//! keeps its location, in the session file too. When the plugin arrives
//! the tab lists; when it fails ([`App::extension_failed`]), or arrives
//! without what it was awaited for, the tab opens at Home with the note a
//! restored tab has whose provider is not there.

use std::collections::BTreeMap;
use std::sync::Arc;

use ext::{ConnectionSection, Decorator, Extension, Level, Registry, t};
use model::{PaneId, TabId, TabSession};
use tracing::{debug, warn};
use types::{Entry, Error, ExtId, Location, ProviderId};
use vfs::Mounts;
use vfs_rick::{RickProvider, Virtual, view_name};

use crate::{App, Event, connections_of, follow_indexes, thumbnails};

/// An enabled plugin that is not loaded yet, and the places it will serve.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Awaited {
    /// The plugin's extension id.
    pub id: String,
    /// The providers it will register.
    pub providers: Vec<ProviderId>,
    /// The views it will register, by name: `trash` for `rick://trash`.
    pub views: Vec<String>,
}

impl Awaited {
    /// Whether `location` is on one of its providers or in one of its
    /// views.
    pub(crate) fn serves(&self, location: &Location) -> bool {
        self.providers.contains(&location.provider)
            || view_name(location).is_some_and(|view| self.views.iter().any(|name| name == view))
    }
}

/// How much a registry held at one time: what follows is what the
/// extensions loaded since have registered.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Mark {
    manifests: usize,
    providers: usize,
    views: usize,
    connectors: usize,
    decorators: usize,
    actions: usize,
    previewers: usize,
    search_indexes: usize,
    settings: usize,
}

impl Mark {
    /// What `registry` holds now.
    pub fn of(registry: &Registry) -> Self {
        Self {
            manifests: registry.manifests().len(),
            providers: registry.providers().len(),
            views: registry.views().len(),
            connectors: registry.connectors().len(),
            decorators: registry.decorators().len(),
            actions: registry.actions().len(),
            previewers: registry.previewers().len(),
            search_indexes: registry.search_indexes().len(),
            settings: registry.settings_schemas().len(),
        }
    }

    /// Mounts the providers registered since, and hands `rick` the views
    /// and the overview each connection's provider is listed in.
    pub fn serve(self, registry: &Registry, mounts: &Mounts, rick: &RickProvider) {
        for provider in &registry.providers()[self.providers..] {
            // The virtual locations are the kernel's.
            if provider.id() != ProviderId::RICK {
                mounts.mount(Arc::clone(provider));
            }
        }
        for (name, provider) in &registry.views()[self.views..] {
            rick.add_view(name, Arc::clone(provider));
        }
        for kind in registry.manifests()[self.manifests..]
            .iter()
            .flat_map(|manifest| manifest.connections)
        {
            rick.add_section(kind.provider, kind.section);
        }
    }

    /// Notes the actions registered since, and the schemes of the providers
    /// and views, as those of the extension `id`.
    pub fn own(
        self,
        registry: &Registry,
        id: ExtId,
        actions: &mut BTreeMap<&'static str, ExtId>,
        schemes: &mut BTreeMap<ExtId, Vec<String>>,
    ) {
        for action in &registry.actions()[self.actions..] {
            actions.insert(action.id().0, id);
        }
        let providers = registry.providers()[self.providers..].iter();
        let views = registry.views()[self.views..].iter();
        let mut served: Vec<String> = providers
            .map(|provider| format!("{}://", provider.id().0))
            .chain(views.map(|(name, _)| format!("rick://{name}")))
            .collect();
        served.dedup();
        if !served.is_empty() {
            schemes.insert(id, served);
        }
    }
}

/// The mounted providers listed in `section` of the side panel, sorted.
pub(crate) fn providers_in(
    section: ConnectionSection,
    registry: &Registry,
    mounts: &Mounts,
) -> Vec<ProviderId> {
    let mut providers: Vec<ProviderId> = mounts
        .ids()
        .into_iter()
        .filter(|id| registry.section_of(*id) == Some(section))
        .collect();
    providers.sort();
    providers
}

/// The notice for the extension `id` that did not register.
pub(crate) fn refused(id: ExtId, error: &Error) -> Event {
    warn!(%error, ext = id.0, "extension refused");
    Event::Notify {
        level: Level::Error,
        text: t!(
            "notice-extension-refused",
            name = id.0,
            error = error.to_string()
        ),
    }
}

/// The note of a tab that opened at Home because nothing serves `location`.
fn not_available(location: &Location) -> String {
    t!(
        "note-not-available",
        provider = location.provider.to_string(),
        path = location.path.to_string()
    )
}

/// Sends the saved `tab` Home, with the note, when its provider is not
/// mounted and none of the `awaited` plugins brings it; whether it did.
pub(crate) fn not_served(
    mounts: &Mounts,
    awaited: &[Awaited],
    home: &Location,
    tab: &mut TabSession,
) -> bool {
    let there = |location: &Location| {
        mounts.provider(location.provider).is_some()
            || awaited.iter().any(|plugin| plugin.serves(location))
    };
    // Back never returns to what is gone.
    let history = &mut tab.unsaved.history;
    history.back.retain(|step| there(&step.location));
    history.forward.retain(|step| there(&step.location));
    let there = there(&tab.location);
    if !there {
        tab.note = Some(not_available(&tab.location));
        tab.location = home.clone();
    }
    !there
}

impl App {
    /// Registers an extension while the application runs: what it brings
    /// is there at once, in the menus, in the folders that are open and
    /// for the tabs that waited for it. The plugin's row is the caller's
    /// ([`set_plugins`](Self::set_plugins)). One that is refused is told
    /// as at the start, and counts as [failed](Self::extension_failed).
    pub fn extension_arrived(&mut self, ext: &dyn Extension, events: &mut Vec<Event>) {
        let id = ext.manifest().id;
        let since = Mark::of(&self.registry);
        if let Err(error) = self.registry.load(ext) {
            events.push(refused(id, &error));
            self.extension_failed(id.0, events);
            return;
        }
        debug!(ext = id.0, "extension registered after the start");
        since.own(
            &self.registry,
            id,
            &mut self.action_owners,
            &mut self.provider_schemes,
        );
        since.serve(&self.registry, &self.mounts, &self.rick);
        self.ext_settings
            .load(&self.registry.settings_schemas()[since.settings..]);
        for connector in &self.registry.connectors()[since.connectors..] {
            connector.update(connections_of(&self.model.settings, connector.provider()));
        }
        let indexes = &self.registry.search_indexes()[since.search_indexes..];
        follow_indexes(indexes, &self.mailbox);
        self.sync_search_indexes();
        self.list_new_sections(since);
        // Before the views: listing one again asks every decorator.
        self.ask_new_decorators(since, events);
        self.list_new_views(since);
        self.ask_new_previewers(since);
        self.suggest_markers_changed();
        events.push(Event::ExtensionArrived { id });
        self.end_wait(id.0, events);
    }

    /// The plugin `id` was awaited and will not come: the tabs that waited
    /// for it open at Home, each with a note. Why it failed is in the
    /// plugin's row, which is the caller's
    /// ([`set_plugins`](Self::set_plugins)).
    pub fn extension_failed(&mut self, id: &str, events: &mut Vec<Event>) {
        self.end_wait(id, events);
    }

    /// Whether nothing serves `location` yet and a plugin that is still
    /// being loaded will.
    pub(crate) fn awaits(&self, location: &Location) -> bool {
        self.awaited.iter().any(|plugin| plugin.serves(location))
            && !served(&self.mounts, &self.rick, location)
    }

    /// The plugin `id` is awaited no longer: the tabs at what it brought
    /// list, those at what nobody serves open at Home.
    fn end_wait(&mut self, id: &str, events: &mut Vec<Event>) {
        let ended: Vec<Awaited> = self.awaited.extract_if(.., |p| p.id == id).collect();
        let (mounts, rick, awaited) = (&self.mounts, &self.rick, &self.awaited);
        let gone = |location: &Location| {
            ended.iter().any(|plugin| plugin.serves(location))
                && !awaited.iter().any(|plugin| plugin.serves(location))
                && !served(mounts, rick, location)
        };
        let notes: Vec<(TabId, String)> = self
            .model
            .panes()
            .flat_map(|(_, pane)| pane.tabs())
            .filter_map(|id| Some((*id, self.model.tab(*id)?)))
            .filter(|(_, tab)| tab.kind.lists() && gone(&tab.location))
            .map(|(id, tab)| (id, not_available(&tab.location)))
            .collect();
        self.model.evacuate(&gone, &self.home);
        for (tab, note) in notes {
            self.model.set_note(tab, Some(note));
        }
        self.sync_panes(events);
        self.sync_preview();
        self.sync_session();
    }

    /// Lists the overviews the providers registered `since` belong to, and
    /// the Favorites, where one of their places may be pinned.
    fn list_new_sections(&mut self, since: Mark) {
        let kinds: Vec<_> = self.registry.manifests()[since.manifests..]
            .iter()
            .flat_map(|manifest| manifest.connections)
            .collect();
        let has = |section| kinds.iter().any(|kind| kind.section == section);
        let (cloud, network) = (
            has(ConnectionSection::Cloud),
            has(ConnectionSection::Network),
        );
        if cloud {
            self.model.cloud_providers =
                providers_in(ConnectionSection::Cloud, &self.registry, &self.mounts);
            self.rick.changed(Virtual::Cloud);
            self.refresh_cloud();
        }
        if self.registry.providers().len() > since.providers {
            // A pin nobody served is listed as a folder until it can be
            // examined.
            self.rick.changed(Virtual::Favorites);
        }
        if network {
            self.model.network_providers =
                providers_in(ConnectionSection::Network, &self.registry, &self.mounts);
            self.rick.changed(Virtual::Network);
            self.refresh_network();
        }
    }

    /// Lists the panes again that show a view registered `since`: `rick://`
    /// has listed it as empty or not there.
    fn list_new_views(&mut self, since: Mark) {
        let new = &self.registry.views()[since.views..];
        let panes: Vec<PaneId> = self
            .live
            .iter()
            .filter(|(_, live)| {
                view_name(&live.key.location)
                    .is_some_and(|view| new.iter().any(|(name, _)| name == view))
            })
            .map(|(pane, _)| *pane)
            .collect();
        for pane in panes {
            self.refresh(pane);
        }
    }

    /// Has the decorators registered `since` look at the folders that are
    /// open: at what is listed now, and with the others at what follows.
    fn ask_new_decorators(&mut self, since: Mark, events: &mut Vec<Event>) {
        let new = self.registry.decorators()[since.decorators..].to_vec();
        if new.is_empty() {
            return;
        }
        let mut asked: Vec<(PaneId, Vec<Arc<dyn Decorator>>)> = Vec::new();
        for (pane, live) in &mut self.live {
            // What a search found is not decorated.
            if live.key.search.is_some() {
                continue;
            }
            let applying: Vec<Arc<dyn Decorator>> = new
                .iter()
                .filter(|decorator| decorator.applies_to(&live.key.location))
                .cloned()
                .collect();
            if !applying.is_empty() {
                live.decorators.extend(applying.iter().cloned());
                asked.push((*pane, applying));
            }
        }
        for (pane, decorators) in asked {
            let Some(live) = self.live.get(&pane) else {
                continue;
            };
            for decorator in &decorators {
                for watched in decorator.invalidates_on(&live.key.location) {
                    self.watch_invalidation(pane, live.generation, live.cancel.clone(), &watched);
                }
            }
            let entries: Vec<Entry> = self
                .model
                .active_tab(pane)
                .map_or_default(|(_, tab)| tab.entries().cloned().collect());
            // An empty folder is asked about once it is known to be empty.
            if live.complete || !entries.is_empty() {
                self.decorate_with(pane, &decorators, &entries, events);
            }
        }
        if new.iter().any(|decorator| decorator.offers_timelines()) {
            self.forget_timelines();
            for pane in self.model.all_panes() {
                self.sync_timeline(pane);
            }
        }
    }

    /// Opens the previews again that a previewer registered `since` would
    /// have been chosen for, and draws the thumbnails under way again. A
    /// preview that is being opened is looked at when it answers.
    fn ask_new_previewers(&mut self, since: Mark) {
        let new = &self.registry.previewers()[since.previewers..];
        if new.is_empty() {
            return;
        }
        let panes: Vec<PaneId> = self
            .preview
            .iter()
            .filter(|(_, job)| job.scored.as_ref().is_some_and(|s| s.outscored_by(new)))
            .map(|(pane, _)| *pane)
            .collect();
        let previewers = self.registry.previewers();
        self.thumbnails
            .again(|entry| thumbnails::alone(previewers, entry));
        self.start_thumbnails();
        for pane in panes {
            self.restart_preview(pane);
        }
    }
}

/// Whether something serves `location`.
fn served(mounts: &Mounts, rick: &RickProvider, location: &Location) -> bool {
    match view_name(location) {
        Some(view) => rick.view(view).is_some(),
        None => mounts.provider(location.provider).is_some(),
    }
}
