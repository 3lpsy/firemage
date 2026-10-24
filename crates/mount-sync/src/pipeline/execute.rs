use super::{ContentPins, Schedule, capture::CaptureState};
use crate::{Coordinator, Endpoint, progress::ApplyState};
use firemage_mount_types::{EntryKind, Manifest, SyncPhase};
use std::io;

impl Coordinator {
    pub(crate) fn apply_pipeline(
        &mut self,
        source: &mut dyn Endpoint,
        guest: &mut dyn Endpoint,
        schedule: Schedule,
    ) -> io::Result<(Manifest, Manifest)> {
        self.prepare_staging_pins()?;
        self.pipeline_pins = Some(ContentPins {
            external: self.pinned_digests(),
            window: Default::default(),
        });
        let context = self.operation.as_ref().unwrap().clone();
        context.plan_pipeline_staging_bytes(schedule.staging_bytes);
        let mut applied = ApplyState::new(&self.progress.active.as_ref().unwrap().plan);
        let mut capture = CaptureState::default();
        let result = (|| {
            for range in &schedule.windows {
                context.checkpoint()?;
                let plan = &self.progress.active.as_ref().unwrap().plan;
                // Protect targets before capture can trigger quota maintenance.
                self.pipeline_pins.as_mut().unwrap().window = plan.operations[range.clone()]
                    .iter()
                    .filter_map(|operation| operation.desired.as_ref())
                    .filter_map(|entry| {
                        if let EntryKind::File { digest, .. } = entry.kind {
                            Some(digest)
                        } else {
                            None
                        }
                    })
                    .collect();
                capture.ready.clear();
                context.set_phase(SyncPhase::Staging);
                self.stage_window(source, guest, &schedule, range.clone(), &mut capture)?;
                context.set_phase(SyncPhase::Applying);
                self.apply_progress_range(source, guest, &mut applied, range.clone())?;
                // Range success includes every outcome barrier; only its bounded candidates retire.
                capture.ready.clear();
                let mut pins = self.pipeline_pins.take().unwrap();
                let retired = std::mem::take(&mut pins.window);
                let collected =
                    self.collect_content_candidates(&retired, &|digest| pins.is_pinned(digest));
                self.pipeline_pins = Some(pins);
                collected?;
            }
            Ok(applied.finish())
        })();
        if result.is_err() {
            // The caller always settles prior effects, even if this checkpoint itself fails.
            self.checkpoint_pipeline_capture(&capture.ready)?;
        }
        result
    }
}
