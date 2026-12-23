//! 二つ以上の呼び出しが重なるときの順番。起こり得るものを、すべて並べる。

use crate::actor::Ask;
use crate::trial::{Call, Started, Step, Trial};

/// 何番目の呼び出しが次に進むかを並べたもの。`steps` は、呼び出しごとの段の数。
///
/// 一つの呼び出しの中の順は変わらない。`orders(&[2, 2])` は6通りになる。
pub fn orders(steps: &[usize]) -> Vec<Vec<usize>> {
    if steps.iter().all(|&left| left == 0) {
        return vec![Vec::new()];
    }
    let mut all = Vec::new();
    for next in (0..steps.len()).filter(|&i| steps[i] > 0) {
        let mut rest = steps.to_vec();
        rest[next] -= 1;
        for mut order in orders(&rest) {
            order.insert(0, next);
            all.push(order);
        }
    }
    all
}

enum Lane<'t> {
    Ready(Ask<'t>),
    Held(Started<'t>),
    Done(Call),
}

impl<'t> Trial<'t> {
    /// 呼び出しを、この流れの順番（`orders(&[2, 2, ...])` の1つ）で進める。
    ///
    /// 1段目で、始めて、台本の `gate` の行で待つまで進める。2段目で、放して、終わりを待つ。
    /// `when` が `reply` の行なら、1段目が製品の処理、2段目が返事になる。
    pub fn interleave(&self, asks: Vec<(Ask<'t>, &str)>) -> Step<Vec<Call>> {
        let gates: Vec<&str> = asks.iter().map(|(_, gate)| *gate).collect();
        let lanes = asks.into_iter().map(|(ask, _)| Some(Lane::Ready(ask)));
        let mut lanes: Vec<Option<Lane>> = lanes.collect();
        let mut last = 0;
        for &next in self.order() {
            let lane = lanes.get_mut(next).ok_or("順番に、ない呼び出しがある")?;
            *lane = Some(match lane.take() {
                Some(Lane::Ready(ask)) => {
                    let started = ask.start()?;
                    started.reach(gates[next])?;
                    Lane::Held(started)
                }
                Some(Lane::Held(started)) => {
                    started.release(gates[next])?;
                    let call = started.finish()?;
                    // 放した順に終わったことを、記録で確かめる。
                    if call.ended_at < last {
                        return Err("放した順と、終わった順が違う".into());
                    }
                    last = call.ended_at;
                    Lane::Done(call)
                }
                Some(Lane::Done(_)) | None => return Err("順番の段が多すぎる".into()),
            });
        }
        let done = lanes.into_iter().map(|lane| match lane {
            Some(Lane::Done(call)) => Ok(call),
            _ => Err("順番の段が足りず、終わらない呼び出しがある".to_owned()),
        });
        done.collect()
    }
}

#[test]
fn every_order_is_listed_once() {
    use std::collections::BTreeSet;
    assert_eq!(orders(&[1, 1]), [[0, 1], [1, 0]]);
    for (steps, count) in [(vec![2, 2], 6), (vec![2, 2, 2], 90), (vec![3, 1], 4)] {
        let all = orders(&steps);
        assert_eq!(all.len(), count);
        assert_eq!(all.iter().collect::<BTreeSet<_>>().len(), count);
        for order in all {
            let counted = (0..steps.len()).map(|i| order.iter().filter(|&&n| n == i).count());
            assert!(counted.eq(steps.iter().copied()));
        }
    }
}
