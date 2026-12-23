fn main() {
    // The UI tests find elements through this, and a release has no use for it.
    let debug = std::env::var("PROFILE").is_ok_and(|profile| profile == "debug");
    let config = slint_build::CompilerConfiguration::new()
        .with_style("fluent".into())
        .with_debug_info(debug);
    slint_build::compile_with_config("ui/app.slint", config).expect("the interface compiles");

    #[cfg(windows)]
    {
        println!("cargo:rerun-if-changed=icons/app.ico");
        winresource::WindowsResource::new()
            .set_icon("icons/app.ico")
            .compile()
            .expect("the icon can be added to the program");
    }
}
