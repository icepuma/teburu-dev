//! VBA project/form fixture helpers re-exported from `teburu-vba`.
//!
//! The builders are deterministic and emit spec-shaped CFB/MS-OVBA bytes
//! without any ambient I/O. No macro is ever executed by these helpers.

pub use teburu_vba::fixture::{
    FixtureError, FixtureModule, FixtureProtection, FixtureReference, VbaProjectBuilder,
};

/// Re-exported fixture builders for convenient test imports.
pub use teburu_vba::fixture as builders;

/// Builds a deterministic synthetic `vbaProject.bin` containing standard
/// modules with the supplied `(name, source)` pairs.
///
/// # Errors
///
/// Returns [`FixtureError`] if the project/module definition is invalid or
/// cannot be encoded.
pub fn build_vba_project(
    project_name: &str,
    modules: &[(&str, &str)],
) -> Result<Vec<u8>, FixtureError> {
    let mut builder = VbaProjectBuilder::new().with_project_name(project_name);
    for (name, source) in modules {
        builder = builder.with_module(FixtureModule::standard(*name, *source));
    }
    builder.build()
}

/// Builds a deterministic minimal synthetic `vbaProject.bin` with one
/// standard module named `Module1`.
///
/// # Errors
///
/// Returns [`FixtureError`] if the fixture cannot be encoded.
pub fn minimal_vba_project() -> Result<Vec<u8>, FixtureError> {
    build_vba_project(
        "TeburuFixture",
        &[(
            "Module1",
            "Attribute VB_Name = \"Module1\"\r\nPublic Function Add(ByVal a As Long, ByVal b As Long) As Long\r\n    Add = a + b\r\nEnd Function\r\n",
        )],
    )
}

/// Builds a deterministic synthetic UserForm designer stream (`<Form>/f`)
/// with one text box control, suitable for form-protocol tests.
#[must_use]
pub fn sample_form_designer(caption: &str, control_name: &str) -> String {
    format!(
        "VERSION 5.00\r\nBegin {{G}} Form1\r\n   Caption = \"{caption}\"\r\n   Begin {{G}} TextBox\r\n      Name = \"{control_name}\"\r\n      Caption = \"{control_name}\"\r\n   End\r\nEnd\r\n"
    )
}

/// Re-exported fixture types used by callers constructing custom modules.
pub use teburu_vba::fixture::FixtureModule as ModuleFixture;
/// Re-exported fixture protection configurations.
pub use teburu_vba::fixture::FixtureProtection as ProtectionFixture;
/// Re-exported fixture reference definitions.
pub use teburu_vba::fixture::FixtureReference as ReferenceFixture;
/// Re-exported fixture project builder.
pub use teburu_vba::fixture::VbaProjectBuilder as ProjectBuilder;
