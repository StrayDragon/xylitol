// ~keep
// 通用纯函数状态机与 NSH Signal 桥：零 actor 实例、原生支持 HMR 保活与 batch() 合并写入，供导航及后续多台 UI 状态机复用。

import { batch, signal } from "nsh";
import {
  initialTransition,
  transition,
  type EventObject,
  type ExecutableActionObject,
  type PureMachineSnapshot,
  type PureStateMachine,
} from "../vendor/xstate";

export interface MountedPureMachine<TContext, TEvent extends EventObject, TProjected> {
  readonly snapshot: () => PureMachineSnapshot<TContext, TEvent>;
  readonly state: () => TProjected;
  dispatch(event: TEvent): {
    readonly state: TProjected;
    readonly effects: readonly string[];
    readonly changed: boolean;
  };
  reset(nextMachine?: PureStateMachine<TContext, TEvent>): TProjected;
}

export interface MountPureMachineOptions<TContext, TEvent extends EventObject, TProjected> {
  project(snapshot: PureMachineSnapshot<TContext, TEvent>): TProjected;
  isSameState?(prev: TProjected, next: TProjected): boolean;
  onEffects?(effects: readonly string[], state: TProjected): void;
}

function extractEffectTypes(actions: readonly ExecutableActionObject[]): string[] {
  const effects: string[] = [];
  for (const action of actions) {
    if (action && typeof action.type === "string" && !action.type.startsWith("xstate.")) {
      effects.push(action.type);
    }
  }
  return effects;
}

export function mountPureMachine<TContext, TEvent extends EventObject, TProjected>(
  machine: PureStateMachine<TContext, TEvent>,
  options: MountPureMachineOptions<TContext, TEvent, TProjected>,
): MountedPureMachine<TContext, TEvent, TProjected> {
  let activeMachine = machine;
  const [initSnap] = initialTransition(activeMachine);
  const snapSig = signal<PureMachineSnapshot<TContext, TEvent>>(initSnap);
  const projSig = signal<TProjected>(options.project(initSnap));

  const dispatch = (event: TEvent) => {
    const prevSnap = snapSig();
    const prevProj = projSig();
    const [nextSnap, actions] = transition(activeMachine, prevSnap, event);
    const nextProj = options.project(nextSnap);
    const effects = extractEffectTypes(actions);
    const changed = options.isSameState
      ? !options.isSameState(prevProj, nextProj) || effects.length > 0
      : nextSnap !== prevSnap || effects.length > 0;

    if (changed) {
      batch(() => {
        snapSig.set(nextSnap);
        projSig.set(nextProj);
      });
    }
    if (effects.length > 0 && options.onEffects) {
      options.onEffects(effects, nextProj);
    }
    return { state: nextProj, effects, changed };
  };

  const reset = (nextMachine?: PureStateMachine<TContext, TEvent>): TProjected => {
    if (nextMachine) activeMachine = nextMachine;
    const [freshSnap] = initialTransition(activeMachine);
    const freshProj = options.project(freshSnap);
    batch(() => {
      snapSig.set(freshSnap);
      projSig.set(freshProj);
    });
    return freshProj;
  };

  return {
    snapshot: () => snapSig(),
    state: () => projSig(),
    dispatch,
    reset,
  };
}
