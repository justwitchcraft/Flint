//! Gives the program its icon and version on Windows. Other systems keep these elsewhere.

fn main() {
    println!("cargo:rerun-if-changed=assets/flint.ico");
    #[cfg(windows)]
    winresource::WindowsResource::new()
        .set_icon("assets/flint.ico")
        .set("FileDescription", "Flint")
        .set("ProductName", "Flint")
        .compile()
        .expect("the resources of the program are valid");
}
