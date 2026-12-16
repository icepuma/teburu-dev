use super::*;
use crate::project::VbaProject;

#[test]
fn minimal_project_roundtrips() {
    let bytes = VbaProjectBuilder::new()
            .with_module(FixtureModule::standard(
                "Module1",
                "Attribute VB_Name = \"Module1\"\r\nOption Explicit\r\nPublic Sub Hello()\r\nEnd Sub\r\n",
            ))
            .build()
            .expect("fixture builds");
    let project = VbaProject::parse(&bytes).expect("fixture parses");
    assert_eq!(project.metadata().name.as_deref(), Some("VBAProject"));
    assert_eq!(project.metadata().codepage, 1252);
    assert_eq!(project.modules().len(), 1);
    let module = project.module("Module1").expect("module");
    assert_eq!(module.kind, ModuleKind::Standard);
    assert_eq!(module.header.vb_name.as_deref(), Some("Module1"));
    assert!(module.header.options.explicit);
    assert_eq!(module.procedures.len(), 1);
    assert_eq!(module.procedures[0].name, "Hello");
    assert_eq!(project.name_maps().len(), 1);
    assert!(!project.is_protected());
    assert!(project.ensure_executable().is_ok());
}
