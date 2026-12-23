//! シナリオの書き方。守りを外した場合を書かないと、手順を書けない。

use serde_json::Value;

use crate::plan::{Allowed, Fault, Plan, Unguarded, Varies};
use crate::trial::{Step, Trial};

type Steps = Box<dyn Fn(&Trial) -> Step<()> + Send + Sync>;

pub struct Scenario {
    pub plan: Plan,
    /// 試す順番（[`crate::order::orders`]）。
    pub orders: Vec<Vec<usize>>,
    pub steps: Steps,
}

/// 守りを外した場合を、まだ書いていないもの。
pub struct Draft {
    plan: Plan,
    orders: Vec<Vec<usize>>,
}

/// 手順を、まだ書いていないもの。
pub struct Guarded(Draft);

impl Scenario {
    pub fn draft(id: &'static str, rules: &[&'static str], title: &'static str) -> Draft {
        let plan = Plan {
            id,
            rules: rules.to_vec(),
            title,
            uses: Vec::new(),
            faults: Vec::new(),
            checks: Vec::new(),
            unguarded: Unguarded::new(""),
            allows: Vec::new(),
            varies: Vec::new(),
        };
        let orders = vec![Vec::new()];
        Draft { plan, orders }
    }
}

impl Draft {
    /// 動かす製品。
    pub fn uses(mut self, products: &[&'static str]) -> Draft {
        self.plan.uses = products.to_vec();
        self
    }

    /// 中継役の台本の1行と、それが起きる呼び出しの名前。
    pub fn fault(mut self, at: &[&'static str], row: Value) -> Draft {
        let at = at.to_vec();
        self.plan.faults.push(Fault { at, row });
        self
    }

    /// 確かめることの全部。1つでも行わなければ、無効になる。
    pub fn checks(mut self, names: &[&'static str]) -> Draft {
        self.plan.checks = names.to_vec();
        self
    }

    /// 出ると分かっている製品の違反。出なければ、無効になる。
    pub fn allow(mut self, violation: Allowed) -> Draft {
        self.plan.allows.push(violation);
        self
    }

    /// 製品が自分から行い、回数が毎回変わってよい呼び出し。
    pub fn varies(mut self, call: Varies) -> Draft {
        self.plan.varies.push(call);
        self
    }

    /// すべての順番を、それぞれ別の場所で試す。
    pub fn orders(mut self, orders: Vec<Vec<usize>>) -> Draft {
        self.orders = orders;
        self
    }

    pub fn unguarded(mut self, unguarded: Unguarded) -> Guarded {
        self.plan.unguarded = unguarded;
        Guarded(self)
    }
}

impl Guarded {
    pub fn steps(self, steps: impl Fn(&Trial) -> Step<()> + Send + Sync + 'static) -> Scenario {
        let Draft { plan, orders } = self.0;
        Scenario {
            plan,
            orders,
            steps: Box::new(steps),
        }
    }
}
