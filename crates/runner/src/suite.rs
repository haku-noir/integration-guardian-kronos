//! シナリオを、別々の場所で同時に流し、合否を決める。

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

use serde_json::Value;

use crate::actor::SPACE;
use crate::place::Place;
use crate::plan::{Plan, Unguarded};
use crate::report::{Flow, Report, Told};
use crate::scenario::Scenario;
use crate::settings::Settings;
use crate::trial::{Request, Trial};
use crate::ulid;
use crate::verdict::{Outcome, Run, Seen, conclude, judge};

/// 同じ流れを流す回数。
const REPEATS: usize = 2;

/// 1つの場所で流すもの。
struct Job<'s> {
    scenario: &'s Scenario,
    guarded: bool,
    order: usize,
    repeat: usize,
}

/// `jobs` は、同時に流す数。
pub fn run(settings: &Settings, scenarios: &[Scenario], jobs: usize) -> Report {
    let id = ulid::new();
    let mut report = Report::new(settings, &id);
    if scenarios.is_empty() {
        report.stop(Outcome::Invalid, vec!["流すシナリオがない".into()]);
        return report;
    }
    match versions(settings, scenarios, &id) {
        Ok(versions) => report.versions(versions),
        Err((outcome, reasons)) => {
            report.stop(outcome, reasons);
            return report;
        }
    }

    let mut waiting = Vec::new();
    for scenario in scenarios.iter().filter(|s| s.plan.mistakes().is_empty()) {
        for order in 0..scenario.orders.len() {
            for guarded in [true, false] {
                waiting.extend((0..REPEATS).map(|repeat| Job {
                    scenario,
                    guarded,
                    order,
                    repeat,
                }));
            }
        }
    }
    let next = AtomicUsize::new(0);
    let done: Mutex<BTreeMap<usize, (Seen, PathBuf)>> = Mutex::default();
    thread::scope(|scope| {
        for _ in 0..jobs.max(1) {
            scope.spawn(|| {
                loop {
                    let index = next.fetch_add(1, Ordering::Relaxed);
                    let Some(job) = waiting.get(index) else {
                        break;
                    };
                    let played = play(settings, &id, job);
                    let mut done = done.lock().unwrap_or_else(|e| e.into_inner());
                    done.insert(index, played);
                }
            });
        }
    });
    let mut done = done.into_inner().unwrap_or_else(|e| e.into_inner());

    // 流れの並びに戻すので、同時に流しても、1つずつ流しても、同じ結果になる。
    let changed = settings.unchanged().err();
    for scenario in scenarios {
        let (mut runs, mut flows) = (Vec::new(), Vec::new());
        for (index, job) in waiting.iter().enumerate() {
            let Job { guarded, order, .. } = *job;
            if !std::ptr::eq(job.scenario, scenario) {
                continue;
            }
            let Some((mut seen, place)) = done.remove(&index) else {
                continue;
            };
            seen.problems.extend(changed.clone());
            flows.push(Flow {
                guarded,
                order: scenario.orders[order].clone(),
                repeat: job.repeat + 1,
                judged: judge(&scenario.plan, guarded, &seen),
                checks: seen.checks.clone(),
                place: Some(place),
            });
            runs.push(Run {
                guarded,
                order,
                seen,
            });
        }
        let judged = conclude(&scenario.plan, scenario.orders.len(), &runs);
        if judged.outcome == Outcome::Pass {
            for flow in &mut flows {
                let place = flow.place.take().map(|dir| Place { dir });
                report.warn(place.and_then(|place| place.remove().err()));
            }
        }
        report.add(Told {
            plan: &scenario.plan,
            judged,
            flows,
        });
    }
    // 残した場所がなければ、空になっている。
    let _ = fs::remove_dir(settings.places.join(&id));
    report
}

fn play(settings: &Settings, id: &str, job: &Job) -> (Seen, PathBuf) {
    let Job {
        scenario,
        guarded,
        order,
        repeat,
    } = job;
    let plan = &scenario.plan;
    let side = if *guarded { "with" } else { "without" };
    let name = format!("{id}/{}-{side}-{}-{}", plan.id, order + 1, repeat + 1);
    let faults = plan.faults(*guarded);
    let rows: Vec<&Value> = faults.iter().map(|fault| &fault.row).collect();
    let seen = match Place::create(settings, &name, &plan.uses, &rows) {
        Ok(place) => Trial::new(settings, &place, &scenario.orders[*order]).play(
            plan,
            *guarded,
            &scenario.steps,
        ),
        Err(message) => Seen {
            problems: vec![message],
            ..Seen::default()
        },
    };
    (seen, settings.places.join(name))
}

/// 使う製品の版を尋ねる。台本の回数に数えられないように、シナリオとは別の場所で行う。
fn versions(
    settings: &Settings,
    scenarios: &[Scenario],
    id: &str,
) -> Result<BTreeMap<String, Value>, (Outcome, Vec<String>)> {
    let used = |name: &&&str| scenarios.iter().any(|s| s.plan.uses.contains(name));
    let used: Vec<&'static str> = settings.products.keys().filter(used).copied().collect();
    let plan = Plan {
        id: "versions",
        rules: Vec::new(),
        title: "",
        uses: used.clone(),
        faults: Vec::new(),
        checks: Vec::new(),
        unguarded: Unguarded::new(""),
        allows: Vec::new(),
        varies: Vec::new(),
    };
    let place = Place::create(settings, &format!("{id}/versions"), &used, &[])
        .map_err(|message| (Outcome::Invalid, vec![message]))?;
    let found = RefCell::new(BTreeMap::new());
    let seen = Trial::new(settings, &place, &[]).play(&plan, true, &|t| {
        for product in &used {
            let words = ["version", "--space", SPACE, "--json"];
            let request = Request {
                label: product,
                product,
                args: words.map(str::to_owned).into(),
                env: BTreeMap::new(),
                input: None,
            };
            let reply = t.run(request)?.succeeded()?.reply()?;
            if reply["data"]["test_product"] == true && !settings.products[product].stand_in {
                return Err(format!("{product} は試験用の製品なのに、stand_in が false"));
            }
            found
                .borrow_mut()
                .insert((*product).to_owned(), reply["data"].clone());
        }
        Ok(())
    });
    let at = format!("版を尋ねた場所: {}", place.dir.display());
    let told = |mut reasons: Vec<String>| {
        reasons.push(at.clone());
        reasons
    };
    let violations = seen.violations.iter().map(|v| {
        format!(
            "製品の違反（{} version、{}）: {}",
            v.product, v.kind, v.message
        )
    });
    let failed: Vec<String> = violations.chain(seen.leftovers).collect();
    if !failed.is_empty() {
        return Err((Outcome::Fail, told(failed)));
    }
    if !seen.problems.is_empty() {
        return Err((Outcome::Invalid, told(seen.problems)));
    }
    // 消せなくても、結果は変わらない。
    let _ = place.remove();
    Ok(found.into_inner())
}
