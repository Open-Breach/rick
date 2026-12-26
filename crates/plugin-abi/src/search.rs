//! A search across the boundary: what is asked, and what was found.

use std::time::SystemTime;

use ext::{Filter, Query, SearchHit};

use crate::args::{Args, Fault, Pack};

impl Pack<'_> {
    /// What to look for, as the arguments of a
    /// [`SEARCH_QUERY`](crate::contract::SEARCH_QUERY). All filters must
    /// hold, so of two that say how large or how old, the narrower one goes.
    pub fn query(&mut self, query: &Query) {
        self.text("text", query.text.clone());
        if let Some(root) = &query.root {
            self.own_location("root", root.clone());
        }
        self.named("kind", query.kind);
        let (mut min, mut max) = (None, None);
        let (mut after, mut before) = (None, None);
        let (mut extensions, mut skip) = (Vec::new(), Vec::new());
        for filter in &query.filters {
            match filter {
                Filter::Extension(extension) => extensions.push(extension.clone()),
                Filter::MinSize(size) => min = min.max(Some(*size)),
                Filter::MaxSize(size) => max = Some(max.map_or(*size, |m: u64| m.min(*size))),
                Filter::ModifiedAfter(time) => after = after.max(Some(*time)),
                Filter::ModifiedBefore(time) => {
                    before = Some(before.map_or(*time, |b: SystemTime| b.min(*time)));
                }
                Filter::NoHidden => self.bool("no_hidden", true),
                Filter::SkipNames(names) => skip.extend(names.iter().cloned()),
            }
        }
        if !extensions.is_empty() {
            self.texts("extensions", extensions);
        }
        if let Some(size) = min {
            self.uint("min_size", size);
        }
        if let Some(size) = max {
            self.uint("max_size", size);
        }
        if let Some(time) = after {
            self.time("modified_after", time);
        }
        if let Some(time) = before {
            self.time("modified_before", time);
        }
        if !skip.is_empty() {
            self.texts("skip_names", skip);
        }
    }

    /// What was found, as an item of the answer.
    pub fn hits(&mut self, hits: Vec<SearchHit>) {
        let some = hits.iter().any(|hit| hit.snippet.is_some());
        let (entries, snippets): (Vec<_>, Vec<_>) =
            hits.into_iter().map(|hit| (hit.entry, hit.snippet)).unzip();
        self.own_entries("entries", entries);
        if some {
            let snippets = snippets.into_iter().map(Option::unwrap_or_default);
            self.texts("snippets", snippets);
        }
    }
}

impl Args<'_> {
    /// What to look for.
    ///
    /// # Errors
    ///
    /// [`Fault::Bad`] when it does not say so.
    pub fn query(&self) -> Result<Query, Fault> {
        let texts = |name| self.texts(name).into_iter().map(str::to_owned);
        let mut filters: Vec<_> = texts("extensions").map(Filter::Extension).collect();
        filters.extend(self.uint("min_size").map(Filter::MinSize));
        filters.extend(self.uint("max_size").map(Filter::MaxSize));
        filters.extend(self.time("modified_after").map(Filter::ModifiedAfter));
        filters.extend(self.time("modified_before").map(Filter::ModifiedBefore));
        if self.bool("no_hidden") {
            filters.push(Filter::NoHidden);
        }
        if self.given("skip_names") {
            filters.push(Filter::SkipNames(texts("skip_names").collect()));
        }
        let root = self.given("root").then(|| self.location("root").cloned());
        Ok(Query {
            text: self.some_text("text")?.to_owned(),
            root: root.transpose()?,
            kind: self.named("kind")?,
            filters,
        })
    }

    /// What was found, of one item.
    ///
    /// # Errors
    ///
    /// [`Fault::Bad`] when it holds no entries.
    pub fn hits(&self) -> Result<Vec<SearchHit>, Fault> {
        let entries = self.entries("entries")?;
        let mut snippets = self.texts("snippets");
        if snippets.len() != entries.len() {
            // Whose they are cannot be told: an entry could not be read.
            snippets.clear();
        }
        let mut snippets = snippets.into_iter();
        let hits = entries.into_iter().map(|entry| SearchHit {
            entry,
            snippet: snippets
                .next()
                .filter(|text| !text.is_empty())
                .map(str::to_owned),
        });
        Ok(hits.collect())
    }
}
