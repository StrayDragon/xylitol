// ~keep
// 受控弹出菜单出口：包 nsh/base Menu，条目走 MenuItem 单选语义，浮层外观复用公共 popup/listRow Token，Feature Views 不直接触碰 base。

import { Text, type JSX } from "nsh";
import { Menu as BaseMenu, MenuItem } from "nsh/base";
import { POPUP_MOTION } from "./motion";
import { safeHandler, type HandlerErrorSink } from "./safe";
import { SURFACE_CLASSES } from "./tokens";

export interface UiMenuItem {
  readonly id: string;
  readonly label: string;
  readonly selected?: boolean;
  readonly disabled?: boolean;
  readonly testID?: string;
}

export interface UiMenuProps {
  open: boolean;
  items: readonly UiMenuItem[];
  accessibilityLabel: string;
  // ~keep
  /** 触发器：Menu 原生接管其按下与键盘打开。 */
  trigger: JSX.Element;
  testID?: string;
  popupClass?: string;
  onSelect?: (id: string) => void;
  onOpenChange?: (open: boolean) => void;
  onError?: HandlerErrorSink;
}

export function Menu(props: UiMenuProps) {
  const handleOpenChange = safeHandler(
    (event: { open: boolean }) => props.onOpenChange?.(event.open),
    props.onError,
  );
  const handleSelect = safeHandler(
    (id: string) => props.onSelect?.(id),
    props.onError,
  );

  return (
    <BaseMenu
      testID={props.testID}
      open={props.open}
      accessibilityLabel={props.accessibilityLabel}
      popupClass={`${props.popupClass ?? SURFACE_CLASSES.popup} ${POPUP_MOTION.transitionClass}`}
      popupStartingStyle={POPUP_MOTION.startStyle()}
      popupEndingStyle={POPUP_MOTION.endStyle()}
      trigger={props.trigger}
      onOpenChange={handleOpenChange}
    >
      <Each of={props.items} key={(item) => item.id}>
        {(item) => (
          <MenuItem
            testID={item().testID}
            role="menuitemradio"
            checked={item().selected === true}
            disabled={item().disabled === true}
            accessibilityLabel={item().label}
            class={
              item().selected
                ? SURFACE_CLASSES.listRowSelected
                : SURFACE_CLASSES.listRow
            }
            onSelect={() => handleSelect(item().id)}
          >
            <Text class="select-none text-xs">{item().label}</Text>
          </MenuItem>
        )}
      </Each>
    </BaseMenu>
  );
}
