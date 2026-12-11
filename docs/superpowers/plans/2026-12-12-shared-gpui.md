# Jarvis Line shared desktop implementation plan

The next release will share the Rust settings, guided setup and quick panel across macOS and Windows. Version 1.1.0 continues to ship the existing apps. Test the new app from an independent preview archive before changing either production package.

## Design

Use the Mac app's compact left navigation, quiet dark surfaces, grouped controls and waveform identity. On Windows place traffic lights on the right and keep the shortcut menu on right-click. On macOS retain native window controls and the menu bar item. Keep the interface in English. Reading the app state must never opt the user into downloads, hook changes, speech tests or storage removal.

## Implementation and checks

- [ ] Drive both platforms through the bundled Rust CLI in `apps/desktop/src/runtime.rs`. Test command selection, preservation of settings and explicit consent.
- [ ] Isolate platform events in `apps/desktop/src/shell.rs`. Verify launch, notification icon, quick panel, Settings, close, reopen and quit.
- [ ] Build the GPUI views under `apps/desktop/src/ui`. Exercise navigation, drafts, review screens, failures, update checks, accessibility and small windows.
- [ ] Test both native targets in the preview workflow. Check executable layout, licenses, plugin resources and the two voice libraries. Keep preview archives separate from public release assets.
- [ ] Before replacing either stable app, verify the native menu, installed and portable upgrades, uninstall, accessibility and audio on real hardware. Record open differences in the desktop README.
