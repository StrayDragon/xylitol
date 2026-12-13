use crate::bdd::steps_agent_goal_extra::{GoalFactsBdd, goal_facts_bdd};
use rstest_bdd_macros::scenario;

#[scenario(
    path = "llmanspec/specs/agent-goal/agent-goal.feature",
    name = "goal 事实按分支落盘可重建"
)]
fn test_goal_facts_rebuild(goal_facts_bdd: GoalFactsBdd) {}

#[scenario(
    path = "llmanspec/specs/agent-goal/agent-goal.feature",
    name = "fork 子分支不继承父 goal"
)]
fn test_goal_facts_fork_no_inherit(goal_facts_bdd: GoalFactsBdd) {}
