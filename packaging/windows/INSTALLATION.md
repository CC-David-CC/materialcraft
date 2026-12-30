# Windows installation

When you run the MSI directly, it defaults to **Only for me**. It installs under
`%LOCALAPPDATA%\Programs\ArtCraft\MaterialCraft` without requiring administrator permission.
Choose **Everyone** to install under `Program Files\ArtCraft\MaterialCraft` with elevation.
The x86 installer uses the 32-bit Program Files folder on 64-bit Windows. A fresh
ArtCraft Launcher installation defaults to **Everyone** and requests elevation.
Issue #391 is addressed for direct and explicitly requested per-user MSI installs.

For a silent per-user install, pass `ALLUSERS=2 MSIINSTALLPERUSER=1` to `msiexec`.
For a silent machine install or update, pass `ALLUSERS=1`.
The MSI selects its scope before checking for duplicates and resolving the destination.
In the selected context it restores the remembered installation folder unless you supply
an exact `INSTALLFOLDER`. That property carries the chosen path through elevation.

If both a per-user copy for your account and a machine-wide copy are registered, a new
installation or major upgrade is blocked in either scope. Remove the copy in the opposite
scope first. Maintenance and removal of either installed product remain available. A per-user
copy in a different Windows account is outside the installer’s search.

An in-app update uses the shared Craft updater. A machine-wide copy updates in its current
scope. An eligible per-user copy can move to a machine-wide installation, with a per-user
reinstall attempted if the move fails. The default per-user folder moves under
`Program Files\ArtCraft`. A custom folder inside the user profile keeps per-user scope.
The MSI and updater use the same scope policy as [PhotoCraft v0.24.6][reference].

Start Menu and `.mcraft` registration follow the selected context. Uninstall removes
program files and registrations and leaves user data in place.

[reference]: https://github.com/storytold/photocraft/tree/v0.24.6/packaging/windows

## Repeatable metadata tests

On Windows with WiX 5.0.2 and its matching UI extension:

```powershell
./packaging/windows/test-install-policy.ps1 -OutputDirectory ./target/install-policy-tests
```

The script builds x64, x86 and arm64 packages with deliberately non-executable payloads. It
uses the actual package source and compiled database. A Windows Installer session checks
24 scope/registration/maintenance cases, remembered and explicit custom folders, sequencing,
upgrade identity and the original registration inventory recorded in `install-policy.json`.
The release packaging script runs the compiled checker before signing. Packaging CI runs the
small fixture builds without compiling the Rust application.

Never install or distribute the `NOT-INSTALLABLE.msi` fixtures as an app.
Use real payloads in a clean Windows test environment to verify installation, elevation,
legacy upgrades, registry writes, shortcuts, cancellation, rollback and uninstall.
Verify the updater separately and run each architecture on its supported Windows platform.
