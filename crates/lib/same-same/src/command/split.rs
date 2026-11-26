//! The split of a run in files mode that failed or ran past its limit: the
//! texts that the run formatted keep their output, the samples of the other
//! texts' languages run together, and then each of those texts runs alone,
//! until one hangs.

use std::{collections::BTreeSet, fs, path::PathBuf};

use super::{
    run::{self, Batch, Outcome, TEXTS},
    sample,
};
use crate::Unavailable;

// sokf-implements: NORM-4_AC-7
// sokf-implements: NORM-4_AC-8
// sokf-implements: NORM_P-2
/// Settles each text of `chunk`, whose run failed, or ran past its limit
/// where `stopped` holds, in `outcomes`.
pub(super) fn settle(
    batch: &Batch<'_, '_>,
    chunk: &[(usize, PathBuf)],
    stopped: bool,
    outcomes: &mut [Option<Outcome>],
) {
    let texts = batch.texts;
    // sokf-implements: NORM-7_AC-1
    // A text whose file the failed run of a preset's formatter changed was
    // formatted, whatever else failed, because such a formatter writes a
    // file only where it formatted it whole. A run that the runner stopped
    // may have written part of a file, so it formatted nothing, and another
    // program, such as a linter that fixes what it can, may have changed a
    // file that it then failed on.
    if !stopped && batch.run.samples.is_some() {
        for (index, path) in chunk {
            if let Ok(bytes) = fs::read(path)
                && bytes != texts[*index].text.as_bytes()
                && let Ok(text) = String::from_utf8(bytes)
            {
                outcomes[*index] = Some(Outcome::Formed(text));
            }
        }
    }
    let rest: Vec<usize> = chunk
        .iter()
        .map(|(index, _)| *index)
        .filter(|index| outcomes[*index].is_none())
        .collect();
    if rest.is_empty() {
        return;
    }
    // The samples of the languages of the other texts run together, before
    // any text runs alone. A sample that fails shows a fault of the
    // environment, which fails every text, so nothing is kept of them.
    if !samples_format(batch, &rest) {
        for index in rest {
            outcomes[index] = Some(Outcome::Unavailable(Unavailable::SampleFailed));
        }
        return;
    }
    // Each other text runs alone, as a new file, which no process that a
    // stopped run left behind writes, even a text that the batch held
    // alone, because a first run can fail or last longer for a cold start,
    // until one hangs.
    let limit = batch.run.timeout;
    let mut hung = false;
    for index in rest {
        let request = &texts[index];
        let sampled = batch
            .run
            .samples
            .and_then(|samples| samples.of(request.name))
            .is_some();
        if hung {
            outcomes[index] = Some(Outcome::Hung {
                limit,
                sampled: false,
            });
            continue;
        }
        let path = match run::write_text(
            &batch.folder.join(TEXTS).join("alone"),
            &index.to_string(),
            request,
        ) {
            Ok(path) => path,
            Err(why) => {
                outcomes[index] = Some(Outcome::Unavailable(Unavailable::Broken { why }));
                continue;
            }
        };
        let output = batch.exec(&batch.files_args(&[path.as_path()]));
        outcomes[index] = Some(match &output {
            Err(error) => Outcome::Unavailable(Unavailable::Broken {
                why: format!("it didn't run again: {error}"),
            }),
            Ok(alone) if alone.timed_out => {
                hung = true;
                Outcome::Hung { limit, sampled }
            }
            Ok(alone) if !alone.success => Outcome::Failed {
                why: run::why_failed(alone),
                sampled,
            },
            Ok(_) => run::outcome(&output, limit, |alone| {
                run::formed(batch.run, alone, run::read(&path)?, request.text)
            }),
        });
    }
}

/// Whether the samples of the languages of the texts at `rest` format in
/// one run, or the batch has no sample of any of them.
fn samples_format(batch: &Batch<'_, '_>, rest: &[usize]) -> bool {
    let Some(samples) = batch.run.samples else {
        return true;
    };
    let folder = batch.folder.join(TEXTS).join("samples");
    let mut endings = BTreeSet::new();
    let mut files = Vec::new();
    for index in rest {
        let Some((ending, text)) = samples.of(batch.texts[*index].name) else {
            continue;
        };
        if !endings.insert(ending) {
            continue;
        }
        let path = folder.join(format!("{}.{ending}", sample::NAME));
        if fs::create_dir_all(&folder)
            .and_then(|()| fs::write(&path, text))
            .is_err()
        {
            return false;
        }
        files.push(path);
    }
    if files.is_empty() {
        return true;
    }
    let output =
        batch.exec(&batch.files_args(&files.iter().map(PathBuf::as_path).collect::<Vec<_>>()));
    matches!(output, Ok(done) if done.success && !done.timed_out)
}
