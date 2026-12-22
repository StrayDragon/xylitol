import { mount, Text, View } from "nsh";

// ~keep
// Placeholder root: the TUI/Web shell lands here. Until it does, the app renders
// only enough to prove the host boots.
function App() {
  return (
    <View class="flex-1 items-center justify-center bg-background">
      <Text class="text-lg text-foreground">xylitol</Text>
    </View>
  );
}

mount(App);
