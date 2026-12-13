# language: zh-CN
# purpose: xylitol-tui KeybindingsManager：静态 definitions、拥有型用户覆盖与按 id 匹配。
# 图声明: 本 spec 的图谱只示主干方向，具体行为由单测覆盖。

功能: package-tui-keybindings

  @req:r1641
  规则: owned-user-config
    KeybindingsManager 须 接受拥有型用户覆盖配置（键与和弦为 String），使磁盘 JSON 可热加载；definitions 的 id 仍为包/应用静态目录。set_user_bindings 须 按 id 合并覆盖；未知 id 须 忽略且 不得 panic。
  @req:r1642
  规则: 按 ID 匹配键
    KeybindingsManager::matches_event 须 按绑定 id 解析当前生效和弦并与 KeyEvent 比较；默认键在无用户覆盖时 须 等于 definitions.default_keys。

    @decision_table
    场景大纲: 键和弦匹配裁决

      例子:
        | 该 id 有用户覆盖 | KeyEvent 匹配生效和弦 | 匹配结论 |
        | 是 | 是 | 匹配（覆盖和弦） |
        | 是 | 否 | 不匹配 |
        | 否 | 是 | 匹配（默认和弦） |
        | 否 | 否 | 不匹配 |

# re-review(c2827): 复审结论——本 capability 管辖行为不变；分支内改动为 BDD 场景落地、BDD 测试基建（steps/bindings/驱动旋钮与探针）与可见性再导出（2026-09-28）
