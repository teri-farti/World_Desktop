# Windows display and input adapters

The host expects an installed, signed IddCx driver and a locally approved executable compatible with the [virtual-display-rs CLI](https://github.com/MolotovCherry/virtual-display-rs/blob/master/rust/virtual-display-driver-cli/src/main.rs). Set `WD_VDD_CLI` to its absolute path. The adapter runs `add --name <label> <width>x<height>@<fps>`, looks for one new monitor and calls `remove <label>` on teardown. Avoid changing the monitor topology during provisioning. The monitor discovery heuristic cannot establish hardware identity during simultaneous hotplug.

`wd-doctor` checks the PnP name and CLI path separately. Neither check exercises device creation. The repository ships no driver installer or signed driver. HDR negotiation and the per-display audio endpoint are outside the current adapter. The optional IPC types describe the alternate service integration. No local pipe is opened by the CLI adapter.

Only the host can move its foreground window. Restore the window before disconnecting a display. The adapter rejects minimized and maximized windows. An isolated application starts on a separate desktop in an AppContainer and a kill-on-close job. Cooperative GDI rendering supports windows handling WM_PRINT. Test the specific app with a disposable profile. A DirectX-only app may produce black frames. Moving an existing window to a display preserves its original security context.

ViGEmBus is retired. The XInput implementation uses the installed driver. For DS4 extended reports, set `WD_VIGEM_CLIENT` to an absolute, trusted ViGEmClient DLL path before starting the process. This library runs in the host process. The host never installs a driver automatically.
