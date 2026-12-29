//! Gives the Windows executable its icon and what its properties tell.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=packaging/windows/orchestre.ico");

    #[cfg(windows)]
    winresource::WindowsResource::new()
        .set_icon("packaging/windows/orchestre.ico")
        // The task manager and the firewall call the app by its description.
        .set("FileDescription", "Orchestre")
        .set("ProductName", "Orchestre")
        .compile()
        .expect("cannot compile the Windows resources");
}
