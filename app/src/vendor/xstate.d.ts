// ~keep
// XState v5 纯转换子集的类型声明：零外部 npm 依赖，供 nsh check 与 bun test 对齐运行时 app/src/vendor/xstate.js。

export type EventObject = { type: string };

export type StateValue = string | { [key: string]: StateValue };

export interface ActionArgs<TContext, TEvent extends EventObject> {
  context: TContext;
  event: TEvent;
}

export interface GuardArgs<TContext, TEvent extends EventObject> {
  context: TContext;
  event: TEvent;
}

export interface ExecutableActionObject {
  type: string;
  params?: unknown;
}

export interface PureMachineSnapshot<TContext, TEvent extends EventObject = EventObject> {
  readonly value: StateValue;
  readonly context: TContext;
  readonly status: "active" | "done" | "error" | "stopped";
  matches(value: StateValue): boolean;
  can(event: TEvent): boolean;
}

export interface PureStateMachine<TContext, TEvent extends EventObject> {
  readonly id: string;
  readonly config: unknown;
  readonly __context?: TContext;
  readonly __event?: TEvent;
}

export interface AssignAction<TContext = unknown, TEvent extends EventObject = EventObject> {
  readonly type: "xstate.assign";
  readonly __brand?: (ctx: TContext, evt: TEvent) => void;
}

export interface BuiltinGuardObject {
  readonly type: string;
  readonly params?: Record<string, unknown>;
}

export type ActionSpec<
  TContext,
  TEvent extends EventObject,
  TActionName extends string = string,
> =
  | TActionName
  | AssignAction<TContext, TEvent>
  | ((args: ActionArgs<TContext, TEvent>) => void);

export type GuardSpec<
  TContext,
  TEvent extends EventObject,
  TGuardName extends string = string,
> =
  | TGuardName
  | BuiltinGuardObject
  | ((args: GuardArgs<TContext, TEvent>) => boolean);

export interface TransitionConfig<
  TContext,
  TEvent extends EventObject,
  TGuardName extends string = string,
  TActionName extends string = string,
> {
  target?: string | string[];
  guard?: GuardSpec<TContext, TEvent, TGuardName>;
  actions?:
    | ActionSpec<TContext, TEvent, TActionName>
    | readonly ActionSpec<TContext, TEvent, TActionName>[];
  reenter?: boolean;
}

export type TransitionConfigOrTarget<
  TContext,
  TEvent extends EventObject,
  TGuardName extends string = string,
  TActionName extends string = string,
> =
  | string
  | TransitionConfig<TContext, TEvent, TGuardName, TActionName>
  | readonly TransitionConfig<TContext, TEvent, TGuardName, TActionName>[];

export interface StateNodeConfig<
  TContext,
  TEvent extends EventObject,
  TGuardName extends string = string,
  TActionName extends string = string,
> {
  id?: string;
  type?: "atomic" | "compound" | "parallel" | "final" | "history";
  initial?: string;
  entry?:
    | ActionSpec<TContext, TEvent, TActionName>
    | readonly ActionSpec<TContext, TEvent, TActionName>[];
  exit?:
    | ActionSpec<TContext, TEvent, TActionName>
    | readonly ActionSpec<TContext, TEvent, TActionName>[];
  on?: {
    [K in TEvent["type"]]?: TransitionConfigOrTarget<
      TContext,
      Extract<TEvent, { type: K }>,
      TGuardName,
      TActionName
    >;
  } & {
    "*"?: TransitionConfigOrTarget<TContext, TEvent, TGuardName, TActionName>;
  };
  states?: Record<string, StateNodeConfig<TContext, TEvent, TGuardName, TActionName>>;
}

export interface MachineConfig<
  TContext,
  TEvent extends EventObject,
  TGuardName extends string = string,
  TActionName extends string = string,
> extends StateNodeConfig<TContext, TEvent, TGuardName, TActionName> {
  id: string;
  context?: TContext | ((args: { input?: unknown }) => TContext);
}

export interface SetupConfig<
  TContext,
  TEvent extends EventObject,
  TGuards extends Record<string, (args: GuardArgs<TContext, TEvent>) => boolean>,
  TActions extends Record<string, (args: ActionArgs<TContext, TEvent>) => void>,
> {
  types?: {
    context?: TContext;
    events?: TEvent;
  };
  guards?: TGuards;
  actions?: TActions;
}

export function setup<
  TContext,
  TEvent extends EventObject,
  TGuards extends Record<string, (args: GuardArgs<TContext, TEvent>) => boolean> = Record<
    string,
    (args: GuardArgs<TContext, TEvent>) => boolean
  >,
  TActions extends Record<string, (args: ActionArgs<TContext, TEvent>) => void> = Record<
    string,
    (args: ActionArgs<TContext, TEvent>) => void
  >,
>(config: SetupConfig<TContext, TEvent, TGuards, TActions>): {
  createMachine(
    machineConfig: MachineConfig<
      TContext,
      TEvent,
      Extract<keyof TGuards, string>,
      Extract<keyof TActions, string>
    >,
  ): PureStateMachine<TContext, TEvent>;
};

export function createMachine<TContext, TEvent extends EventObject>(
  config: MachineConfig<TContext, TEvent>,
): PureStateMachine<TContext, TEvent>;

export function assign<TContext, TEvent extends EventObject = EventObject>(
  assignment:
    | ((args: ActionArgs<TContext, TEvent>) => Partial<TContext>)
    | {
        [K in keyof TContext]?:
          | TContext[K]
          | ((args: ActionArgs<TContext, TEvent>) => TContext[K]);
      },
): AssignAction<TContext, TEvent>;

export function initialTransition<TContext, TEvent extends EventObject>(
  machine: PureStateMachine<TContext, TEvent>,
): [PureMachineSnapshot<TContext, TEvent>, ExecutableActionObject[]];

export function transition<TContext, TEvent extends EventObject>(
  machine: PureStateMachine<TContext, TEvent>,
  snapshot: PureMachineSnapshot<TContext, TEvent>,
  event: TEvent,
): [PureMachineSnapshot<TContext, TEvent>, ExecutableActionObject[]];

export function stateIn(stateValue: StateValue): BuiltinGuardObject;

export function and<TContext, TEvent extends EventObject, TGuardName extends string = string>(
  guards: readonly GuardSpec<TContext, TEvent, TGuardName>[],
): BuiltinGuardObject;

export function not<TContext, TEvent extends EventObject, TGuardName extends string = string>(
  guard: GuardSpec<TContext, TEvent, TGuardName>,
): BuiltinGuardObject;
