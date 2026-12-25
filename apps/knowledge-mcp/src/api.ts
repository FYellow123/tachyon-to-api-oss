// What only this app's window and its Rust side say to each other, on top of what both apps have
// (@ui/api).

declare module "@ui/api" {
  /// Order of precedence: error > mcp_off > knowledge > ok (the tray icon's too).
  interface HealthStates {
    mcp_off: true;
  }
}

export * from "@ui/api";
