use std::sync::Arc;

use qcrsc::Config;
use qcrsc::pca::{self, PcaError, PcaModel, PcaOptions};
use qcrsc::pipeline;

use crate::components;
use crate::controls::{self, PreviewSettings};
use crate::explorer::{self, Explorer};
use crate::launch::Tab;
use crate::worker::{self, Forest, Job, Preview, Run, WorkerPanic};

pub(crate) struct Analyses {
    pub(crate) clean: Arc<[bool]>,
    pub(crate) clean_count: usize,
    pub(crate) enough_count: usize,
    pub(crate) resamples: usize,
    pub(crate) pca: Analysis<PcaOptions, Result<PcaModel, PcaError>>,
    pub(crate) forest: Analysis<usize, Option<Forest>>,
    pub(crate) preview: Analysis<PreviewKey, Preview>,
    revision: u64,
}

impl Default for Analyses {
    fn default() -> Self {
        Self {
            clean: Arc::default(),
            clean_count: 0,
            enough_count: 0,
            resamples: 200,
            pca: Analysis::default(),
            forest: Analysis::default(),
            preview: Analysis::default(),
            revision: 0,
        }
    }
}

impl Analyses {
    pub(crate) fn replace_run(&mut self) {
        self.revision += 1;
        self.clean = Arc::default();
        self.clean_count = 0;
        self.enough_count = 0;
        self.pca.clear();
        self.forest.clear();
        self.preview.clear();
    }

    pub(crate) fn select_clean(&mut self, run: &Run, config: &Config, enabled: bool) {
        let settings = controls::clean_settings(config, enabled);
        let selection =
            pipeline::select_clean(&run.correction.corrected, &run.after_reports, &settings);
        self.enough_count = selection
            .enough_samples
            .iter()
            .filter(|keep| **keep)
            .count();
        if *self.clean != selection.clean {
            self.revision += 1;
            self.clean_count = selection.clean.iter().filter(|keep| **keep).count();
            self.clean = Arc::from(selection.clean);
            self.pca.clear();
            self.forest.clear();
        }
    }

    pub(crate) fn advance(
        &mut self,
        active: Tab,
        run: &Arc<Run>,
        config: &Config,
        explorer: &Explorer,
    ) {
        let options = components::options(config, run.config.remove_zeros);
        let mark = self.revision;
        self.pca.advance(mark, options, || {
            (active == Tab::Pca && self.clean_count > 0).then(|| {
                let run = Arc::clone(run);
                let clean = Arc::clone(&self.clean);
                Job::spawn("PCA", 0, move |_| {
                    pca::pca(&run.correction.corrected, &clean, &options)
                })
            })
        });
        let resamples = self.resamples;
        self.forest.advance(mark, resamples, || {
            (active == Tab::Forest && self.clean_count > 0).then(|| {
                let run = Arc::clone(run);
                let clean = Arc::clone(&self.clean);
                Job::spawn("Forest plot", self.clean_count, move |progress| {
                    worker::forest(&run, &clean, resamples, progress)
                })
            })
        });
        let key = PreviewKey::new(explorer);
        self.preview.advance(0, key, || {
            (active == Tab::Config && !run.correction.corrected.values.is_empty()).then(|| {
                let run = Arc::clone(run);
                let mut config = run.config.clone();
                key.settings.apply(&mut config);
                let flags = explorer::is_manual(key.settings).then(|| explorer.manual.clone());
                Job::spawn("Feature preview", 0, move |_| {
                    worker::preview(&run, key.feature, &config, flags.as_deref())
                })
            })
        });
    }

    pub(crate) fn pca_result(
        &self,
        options: PcaOptions,
    ) -> Option<&Result<PcaResult, WorkerPanic>> {
        self.pca.result(self.revision, options)
    }

    pub(crate) fn forest_result(&self) -> Option<&Result<Option<Forest>, WorkerPanic>> {
        self.forest.result(self.revision, self.resamples)
    }

    pub(crate) fn preview_result(
        &self,
        explorer: &Explorer,
    ) -> Option<&Result<Preview, WorkerPanic>> {
        self.preview.result(0, PreviewKey::new(explorer))
    }
}

type PcaResult = Result<PcaModel, PcaError>;

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct PreviewKey {
    settings: PreviewSettings,
    feature: usize,
    manual: u64,
}

impl PreviewKey {
    fn new(explorer: &Explorer) -> Self {
        Self {
            settings: explorer.settings,
            feature: explorer.selected,
            manual: explorer.manual_revision,
        }
    }
}

type Ticket<Key> = (u64, Key);

pub(crate) struct Analysis<Key, Output> {
    active: Option<(Ticket<Key>, Job<Output>)>,
    cached: Option<(Ticket<Key>, Result<Output, WorkerPanic>)>,
}

impl<Key, Output> Default for Analysis<Key, Output> {
    fn default() -> Self {
        Self {
            active: None,
            cached: None,
        }
    }
}

impl<Key: Copy + PartialEq, Output: Send + 'static> Analysis<Key, Output> {
    fn clear(&mut self) {
        if let Some((ticket, job)) = &mut self.active {
            ticket.0 = u64::MAX;
            job.abort();
        }
        self.cached = None;
    }

    fn advance(&mut self, mark: u64, key: Key, spawn: impl FnOnce() -> Option<Job<Output>>) {
        let ticket = (mark, key);
        if let Some((running, job)) = &mut self.active {
            if *running != ticket {
                running.0 = u64::MAX;
                job.abort();
            }
            if let Some(result) = job.take_result() {
                if *running == ticket {
                    self.cached = Some((ticket, result));
                }
                self.active = None;
            }
        }
        if self.active.is_none()
            && self
                .cached
                .as_ref()
                .is_none_or(|(cached, _)| *cached != ticket)
            && let Some(job) = spawn()
        {
            self.cached = None;
            self.active = Some((ticket, job));
        }
    }

    fn result(&self, mark: u64, key: Key) -> Option<&Result<Output, WorkerPanic>> {
        let (ticket, result) = self.cached.as_ref()?;
        (*ticket == (mark, key)).then_some(result)
    }

    pub(crate) fn job(&self) -> Option<&Job<Output>> {
        self.active.as_ref().map(|(_, job)| job)
    }
}
