# Windows display and input adapters

![Windows](https://img.shields.io/badge/Windows-0078D6?style=flat)
![IddCx](https://img.shields.io/badge/IddCx-8A2BE2?style=flat)

Setup offers the signed Parsec VDD 0.45 driver for a second screen. With no override, World Desktop opens its control interface directly using the [VDD protocol](https://github.com/nomi-san/parsec-vdd/blob/main/docs/PARSEC_VDD_RE.md). The host keeps the new display alive for the workspace and removes its assigned index on teardown. Use a display mode supported by the driver.

For another IddCx driver, `WD_VDD_CLI` takes precedence. Point it to an approved absolute path compatible with the [virtual-display-rs CLI](https://github.com/MolotovCherry/virtual-display-rs/blob/master/rust/virtual-display-driver-cli/src/main.rs). The adapter runs `add --name <label> <width>x<height>@<fps>`, looks for one new monitor and calls `remove <label>` on teardown. Avoid changes in monitor topology during CLI provisioning.

`wd-doctor` checks the PnP name and queries the Parsec driver version or checks the configured CLI path. Test screen creation separately. HDR negotiation and the per-display audio endpoint are outside the current adapter.

Only the host can move its foreground window. Restore the window before disconnecting a display. The adapter rejects minimized and maximized windows. An isolated application starts on a separate desktop in an AppContainer and a kill-on-close job. Cooperative GDI rendering uses WM_PRINT and [PrintWindow](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-printwindow) on a dedicated worker with a bounded wait. Test the specific app with a disposable profile. A DirectX-only app may produce black frames. Moving an existing window to a display preserves its original security context.

ViGEmBus is retired. The XInput implementation uses the installed driver. For DS4 extended reports, set `WD_VIGEM_CLIENT` to an absolute, trusted ViGEmClient DLL path before starting the process. This library runs in the host process. The host never installs a driver automatically.

## Optional Windows integration test

Run `cargo test -p wd-workspace isolated_process_window -- --ignored` from an interactive Windows logon. This creates a temporary AppContainer profile, starts the built-in Windows version dialog on a private desktop, checks its job membership and SID, reads its client pixels and terminates the job. The test only uses the private window. It does not need the virtual display driver.
