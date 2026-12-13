use std::cell::RefCell;

use rstest::fixture;
use rstest_bdd_macros::{given, then, when};
use xylitol_plugin_sdk::session::{
    AutomationFact, GoalProjection, GoalState, GoalVerdict, SessionEntry, project_goals,
};

#[derive(Default)]
pub struct GoalFactsBdd {
    pub entries: RefCell<Vec<SessionEntry>>,
    pub projected: RefCell<Vec<GoalProjection>>,
    pub child_branch: RefCell<String>,
}

#[fixture]
pub fn goal_facts_bdd() -> GoalFactsBdd {
    GoalFactsBdd::default()
}

#[given("会话分支上已追加 GoalDefined、GoalEvaluated 与 GoalStateChanged 自定义条目")]
pub(crate) fn given_goal_facts_appended(goal_facts_bdd: &GoalFactsBdd) {
    let mut entries = goal_facts_bdd.entries.borrow_mut();
    entries.push(
        AutomationFact::GoalDefined {
            goal_id: "g1".into(),
            branch_id: "parent".into(),
            objective: "tests pass".into(),
            acceptance: "cargo test".into(),
            max_iterations: 3,
            created_at: 0,
        }
        .to_custom_entry(),
    );
    entries.push(
        AutomationFact::GoalStateChanged {
            goal_id: "g1".into(),
            state: GoalState::Running,
            reason: None,
            actor: "evaluator".into(),
            at: 1,
        }
        .to_custom_entry(),
    );
    entries.push(
        AutomationFact::GoalEvaluated {
            goal_id: "g1".into(),
            verdict: GoalVerdict::Met,
            evidence: "cargo test passed".into(),
            iterations_used: 1,
            at: 2,
        }
        .to_custom_entry(),
    );
    entries.push(
        AutomationFact::GoalStateChanged {
            goal_id: "g1".into(),
            state: GoalState::Done,
            reason: None,
            actor: "evaluator".into(),
            at: 3,
        }
        .to_custom_entry(),
    );
}

#[when("从该分支投影重建 goal 状态")]
pub(crate) fn when_project_parent_goal(goal_facts_bdd: &GoalFactsBdd) {
    let entries = goal_facts_bdd.entries.borrow();
    *goal_facts_bdd.projected.borrow_mut() = project_goals(&entries, "parent");
}

#[then("goal 状态由事实重建且不覆盖历史")]
pub(crate) fn then_goal_rebuilt_without_overwrite(goal_facts_bdd: &GoalFactsBdd) {
    assert_eq!(
        goal_facts_bdd.entries.borrow().len(),
        4,
        "goal facts must stay append-only; projection must not rewrite history"
    );
    let goals = goal_facts_bdd.projected.borrow();
    assert_eq!(goals.len(), 1);
    assert_eq!(goals[0].goal_id, "g1");
    assert_eq!(goals[0].state, GoalState::Done);
    assert_eq!(goals[0].iterations_used, 1);
    assert_eq!(goals[0].last_verdict, Some(GoalVerdict::Met));
}

#[given("父分支存在 active goal 且 fork 出子分支")]
pub(crate) fn given_parent_goal_and_fork(goal_facts_bdd: &GoalFactsBdd) {
    goal_facts_bdd.entries.borrow_mut().push(
        AutomationFact::GoalDefined {
            goal_id: "g-parent".into(),
            branch_id: "parent".into(),
            objective: "tests pass".into(),
            acceptance: "cargo test".into(),
            max_iterations: 3,
            created_at: 0,
        }
        .to_custom_entry(),
    );
    *goal_facts_bdd.child_branch.borrow_mut() = "child".into();
}

#[when("在子分支查询 active goal")]
pub(crate) fn when_project_child_goal(goal_facts_bdd: &GoalFactsBdd) {
    let entries = goal_facts_bdd.entries.borrow();
    let child = goal_facts_bdd.child_branch.borrow();
    *goal_facts_bdd.projected.borrow_mut() = project_goals(&entries, &child);
}

#[then("子分支无继承的 active goal")]
pub(crate) fn then_child_has_no_inherited_goal(goal_facts_bdd: &GoalFactsBdd) {
    assert!(
        goal_facts_bdd.projected.borrow().is_empty(),
        "child branch must not inherit parent goal facts"
    );
}
