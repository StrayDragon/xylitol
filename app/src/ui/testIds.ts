// ~keep
// 测试选择器薄辅助：将业务 testID 转为 nsh/test 的 id: 选择器，避免测试内裸串漂移。

export type TestId = string;

export const byId = <T extends string>(id: T) => `id:${id}` as const;
