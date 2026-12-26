//! Integration tests for read-only CFB/MS-OVBA project parsing and fixtures.

use std::io::{Cursor, Read, Seek, SeekFrom, Write};
use std::path::Path;

use teburu_core::Limits;
use teburu_vba::{
    FixtureModule, FixtureProtection, FixtureReference, ModuleKind, OptionCompare, PassMode,
    ProcedureKind, ProjectPasswordVerifier, ProjectVisibility, ProtectionFlags, ProtectionState,
    ReferenceKind, VbaContainer, VbaError, VbaProject, VbaProjectBuilder, Visibility, decompress,
    parse_dir_stream, parse_project_text,
};

fn rich_builder() -> VbaProjectBuilder {
    let module_source = concat!(
        "Attribute VB_Name = \"Module1\"\r\n",
        "Option Explicit\r\n",
        "Option Base 1\r\n",
        "Option Compare Text\r\n",
        "Option Private Module\r\n",
        "Public Sub RunMacro(ByVal value As Long, Optional label As String = \"x\")\r\n",
        "    Dim x As Long\r\n",
        "End Sub\r\n",
        "Private Function Helper(ByRef items() As Variant) As Long\r\n",
        "End Function\r\n",
        "' comment line\r\n",
    );
    let class_source = concat!(
        "Attribute VB_Name = \"Class1\"\r\n",
        "Option Explicit\r\n",
        "Public Event Changed(ByVal value As Long)\r\n",
        "Friend Property Get Value() As Long\r\n",
        "End Property\r\n",
        "Public Property Let Value(ByVal newValue As Long)\r\n",
        "End Property\r\n",
    );
    let document_source = concat!(
        "Attribute VB_Name = \"ThisWorkbook\"\r\n",
        "Attribute VB_Base = \"0{00020819-0000-0000-C000-000000000046}\"\r\n",
        "Attribute VB_Exposed = True\r\n",
        "Private Sub Workbook_Open()\r\n",
        "End Sub\r\n",
    );
    let form_source = concat!(
        "Attribute VB_Name = \"UserForm1\"\r\n",
        "Attribute VB_Base = \"0{00020820-0000-0000-C000-000000000046}\"\r\n",
        "Private Sub UserForm_Click()\r\n",
        "End Sub\r\n",
    );
    VbaProjectBuilder::new()
        .with_project_name("FixtureProject")
        .with_project_id("{A1B2C3D4-E5F6-4789-9ABC-DEF012345678}")
        .with_sys_kind(3)
        .with_lcid(0x0409)
        .with_compat_version(7)
        .with_doc_string("Synthetic project description")
        .with_help_file("C:\\help\\fixture.hlp")
        .with_help_context(42)
        .with_constants("DEBUG_MODE = 1")
        .with_reference(FixtureReference::stdole())
        .with_reference(FixtureReference::Project {
            name: "OtherProject".to_string(),
            libid_absolute: "*\\CC:\\projects\\other.xlsm".to_string(),
            libid_relative: "*\\Cother.xlsm".to_string(),
            major: 0x1234_5678,
            minor: 9,
        })
        .with_reference(FixtureReference::Control {
            name: "MSForms".to_string(),
            libid_twiddled:
                "*\\G{00000000-0000-0000-0000-000000000000}#0.0#0##".to_string(),
            libid_extended:
                "*\\G{896C2D83-5466-46ED-8FAE-4C3E4F85E710}#2.0#0#C:\\Temp\\MSForms.exd#Microsoft Forms 2.0 Object Library"
                    .to_string(),
            extended_name: Some("MSForms".to_string()),
            original_type_lib: [
                0xE1, 0x2E, 0x45, 0x0D, 0x8F, 0xE0, 0x1A, 0x10, 0x85, 0x2E, 0x02, 0x60, 0x8C, 0x4D,
                0x0B, 0xB4,
            ],
            cookie: 0x0102_0304,
        })
        .with_module(
            FixtureModule::standard("Module1", module_source)
                .with_doc_string("Standard module description")
                .with_help_context(7)
                .with_read_only(true)
                .with_private(true)
                .with_performance_cache(vec![0xAA, 0xBB, 0xCC]),
        )
        .with_module(FixtureModule::class("Class1", class_source))
        .with_module(FixtureModule::document("ThisWorkbook", document_source))
        .with_module(FixtureModule::form("UserForm1", form_source))
}

struct AcceptAll;

impl ProjectPasswordVerifier for AcceptAll {
    fn verify_password(&self, project: &VbaProject, password: &str) -> bool {
        project.metadata().name.as_deref() == Some("VBAProject") && password == "secret"
    }
}

struct RejectAll;

impl ProjectPasswordVerifier for RejectAll {
    fn verify_password(&self, _project: &VbaProject, _password: &str) -> bool {
        false
    }
}

#[test]
fn rich_project_roundtrips_modules_references_and_streams() {
    let bytes = rich_builder().build().expect("fixture builds");
    let before = bytes.clone();
    let project = VbaProject::parse(&bytes).expect("fixture parses");
    assert_eq!(bytes, before, "parsing never mutates input bytes");

    let metadata = project.metadata();
    assert_eq!(metadata.name.as_deref(), Some("FixtureProject"));
    assert_eq!(metadata.codepage, 1252);
    assert_eq!(metadata.sys_kind, Some(3));
    assert_eq!(metadata.lcid, Some(0x0409));
    assert_eq!(metadata.lcid_invoke, Some(0x0409));
    assert_eq!(metadata.compat_version, Some(7));
    assert_eq!(metadata.help_context, Some(42));
    assert_eq!(
        metadata.help_file_path.as_deref(),
        Some("C:\\help\\fixture.hlp")
    );
    assert_eq!(metadata.constants.as_deref(), Some("DEBUG_MODE = 1"));
    assert_eq!(
        metadata.id.as_deref(),
        Some("{A1B2C3D4-E5F6-4789-9ABC-DEF012345678}")
    );
    assert_eq!(
        metadata.description.as_deref(),
        Some("Synthetic project description")
    );
    assert!(metadata.references.len() == 3);
    assert_eq!(metadata.references[0].kind, ReferenceKind::Registered);
    assert_eq!(metadata.references[0].name.as_deref(), Some("stdole"));
    let stdole = metadata.references[0].libid.as_ref().expect("libid");
    assert_eq!(stdole.major, Some(2));
    assert_eq!(stdole.reg_name.as_deref(), Some("OLE Automation"));
    assert_eq!(metadata.references[1].kind, ReferenceKind::Project);
    assert_eq!(
        metadata.references[1].project_path_absolute.as_deref(),
        Some("*\\CC:\\projects\\other.xlsm")
    );
    assert_eq!(
        metadata.references[1].project_path_relative.as_deref(),
        Some("*\\Cother.xlsm")
    );
    assert_eq!(metadata.references[1].major_version, Some(0x1234_5678));
    assert_eq!(metadata.references[1].minor_version, Some(9));
    assert_eq!(metadata.references[2].kind, ReferenceKind::Control);
    assert_eq!(
        metadata.references[2].extended_name.as_deref(),
        Some("MSForms")
    );
    assert_eq!(
        metadata.references[2].original_type_lib.as_deref(),
        Some("{0D452EE1-E08F-101A-852E-02608C4D0BB4}")
    );
    assert_eq!(metadata.references[2].cookie, Some(0x0102_0304));
    assert_eq!(
        metadata.references[2]
            .libid_extended
            .as_ref()
            .and_then(|libid| libid.path.as_deref()),
        Some("C:\\Temp\\MSForms.exd")
    );

    assert_eq!(project.modules().len(), 4);
    let module = project.module("Module1").expect("module");
    assert_eq!(module.kind, ModuleKind::Standard);
    assert!(module.read_only);
    assert!(module.private);
    assert_eq!(
        module.doc_string.as_deref(),
        Some("Standard module description")
    );
    assert_eq!(module.help_context, Some(7));
    assert_eq!(module.text_offset, 3);
    assert!(module.source.starts_with("Attribute VB_Name = \"Module1\""));
    assert_eq!(module.header.vb_name.as_deref(), Some("Module1"));
    assert!(module.header.options.explicit);
    assert_eq!(module.header.options.base, 1);
    assert_eq!(module.header.options.compare, OptionCompare::Text);
    assert!(module.header.options.private_module);
    assert_eq!(module.procedures.len(), 2);
    assert_eq!(module.procedures[0].kind, ProcedureKind::Sub);
    assert_eq!(module.procedures[0].name, "RunMacro");
    assert_eq!(module.procedures[0].visibility, Visibility::Public);
    assert_eq!(module.procedures[0].params.len(), 2);
    assert_eq!(
        module.procedures[0].params[0].pass_mode,
        Some(PassMode::ByVal)
    );
    assert!(module.procedures[0].params[1].optional);
    assert_eq!(module.procedures[1].kind, ProcedureKind::Function);
    assert_eq!(module.procedures[1].visibility, Visibility::Private);
    assert_eq!(module.procedures[1].return_type.as_deref(), Some("Long"));
    assert!(module.procedures[1].params[0].is_array);

    let class = project.module("Class1").expect("class module");
    assert_eq!(class.kind, ModuleKind::Class);
    assert_eq!(class.procedures.len(), 3);
    assert_eq!(class.procedures[0].kind, ProcedureKind::Event);
    assert_eq!(class.procedures[1].kind, ProcedureKind::PropertyGet);
    assert_eq!(class.procedures[1].visibility, Visibility::Friend);
    assert_eq!(class.procedures[2].kind, ProcedureKind::PropertyLet);

    let document = project.module("ThisWorkbook").expect("document module");
    assert_eq!(document.kind, ModuleKind::Document);
    assert_eq!(
        document.header.vb_base.as_deref(),
        Some("0{00020819-0000-0000-C000-000000000046}")
    );
    assert_eq!(document.procedures[0].name, "Workbook_Open");

    let form = project.module("UserForm1").expect("form module");
    assert_eq!(form.kind, ModuleKind::Form);
    assert!(project.container().has_storage("UserForm1"));
    assert!(project.stream("UserForm1/f").is_some());

    assert_eq!(project.name_maps().len(), 4);
    assert_eq!(project.name_maps()[0].unicode, "Module1");
    let names: Vec<&str> = project
        .streams()
        .iter()
        .map(|info| info.name.as_str())
        .collect();
    assert!(names.contains(&"PROJECT"));
    assert!(names.contains(&"PROJECTwm"));
    assert!(names.contains(&"VBA/dir"));
    assert!(names.contains(&"VBA/Module1"));
    assert!(names.contains(&"VBA/UserForm1"));
    assert!(project.stream("PROJECT").is_some());
    assert!(project.stream("VBA/dir").is_some());
    assert!(!project.is_protected());
    assert!(project.ensure_executable().is_ok());
    assert!(format!("{project}").contains("FixtureProject"));
}

#[test]
fn shift_jis_project_and_module_source_roundtrip() {
    let source = "Attribute VB_Name = \"日本語\"\r\nOption Compare Text\r\nPublic Sub 挨拶()\r\n    ' こんにちは\r\nEnd Sub\r\n";
    let bytes = VbaProjectBuilder::new()
        .with_codepage(932)
        .with_project_name("プロジェクト")
        .with_module(FixtureModule::standard("日本語", source).with_doc_string("説明"))
        .build()
        .expect("shift-jis fixture builds");
    let project = VbaProject::parse(&bytes).expect("parses");
    assert_eq!(project.metadata().codepage, 932);
    assert_eq!(project.metadata().name.as_deref(), Some("プロジェクト"));
    let module = project.module("日本語").expect("unicode module name");
    assert_eq!(module.stream_name, "日本語");
    assert_eq!(module.doc_string.as_deref(), Some("説明"));
    assert_eq!(module.header.vb_name.as_deref(), Some("日本語"));
    assert!(module.source.contains("こんにちは"));
    assert!(module.source.contains("挨拶"));
    assert_eq!(module.procedures[0].name, "挨拶");
    assert_eq!(project.name_maps()[0].mbcs, "日本語");
    assert_eq!(project.name_maps()[0].unicode, "日本語");
    assert!(
        project.warnings().is_empty(),
        "warnings: {:?}",
        project.warnings()
    );
}

#[test]
fn protected_projects_parse_but_reject_execution() {
    for protection in [
        FixtureProtection::PasswordProtected,
        FixtureProtection::Locked,
        FixtureProtection::Hidden,
    ] {
        let bytes = VbaProjectBuilder::new()
            .with_protection(protection)
            .with_seed(42)
            .with_module(FixtureModule::standard(
                "Module1",
                "Attribute VB_Name = \"Module1\"\nSub Secret()\nEnd Sub\n",
            ))
            .build()
            .expect("fixture builds");
        let project = VbaProject::parse(&bytes).expect("protected project parses");
        assert!(project.is_protected());
        assert!(project.stream("VBA/Module1").is_some());
        let error = project.ensure_executable().expect_err("must reject");
        assert!(matches!(error, VbaError::ProtectedProject { .. }));
        assert!(error.to_string().contains("protected") || error.to_string().contains("hidden"));
        if protection == FixtureProtection::Hidden {
            assert_eq!(
                project.metadata().protection.visibility,
                ProjectVisibility::Hidden
            );
        } else {
            assert!(matches!(
                project.metadata().protection.state,
                ProtectionState::Protected(_)
            ));
            assert_eq!(project.metadata().protection.password_protected, Some(true));
        }
        assert!(
            project
                .ensure_executable_with_verifier(Some("wrong"), Some(&RejectAll))
                .is_err()
        );
        assert!(
            project
                .ensure_executable_with_verifier(None, Some(&AcceptAll))
                .is_err()
        );
        // Verifier hook can authorize execution without modifying project bytes.
        let accepted = project.ensure_executable_with_verifier(Some("secret"), Some(&AcceptAll));
        if project.metadata().name.as_deref() == Some("VBAProject") {
            assert!(accepted.is_ok());
        }
    }
}

#[test]
fn unprotected_custom_and_missing_protection_fields() {
    let bytes = VbaProjectBuilder::new()
        .with_module(FixtureModule::standard("M", "Attribute VB_Name = \"M\"\n"))
        .build()
        .expect("fixture");
    let project = VbaProject::parse(&bytes).expect("parses");
    let protection = &project.metadata().protection;
    assert_eq!(protection.state, ProtectionState::Unprotected);
    assert_eq!(protection.visibility, ProjectVisibility::Visible);
    assert_eq!(protection.password_protected, Some(false));
    assert!(protection.raw_cmg.is_some());
    assert!(!project.is_protected());

    let omitted = VbaProjectBuilder::new()
        .without_protection_fields()
        .with_module(FixtureModule::standard("M", "Attribute VB_Name = \"M\"\n"))
        .build()
        .expect("fixture");
    let project = VbaProject::parse(&omitted).expect("parses");
    assert!(!project.is_protected());
    assert_eq!(project.metadata().protection.raw_cmg, None);
    assert!(project.ensure_executable().is_ok());

    let custom = VbaProjectBuilder::new()
        .with_protection(FixtureProtection::Custom {
            flags: ProtectionFlags {
                user_protected: true,
                host_protected: false,
                vbe_protected: false,
            },
            visible: true,
            password_protected: false,
        })
        .with_module(FixtureModule::standard("M", "Attribute VB_Name = \"M\"\n"))
        .build()
        .expect("fixture");
    let project = VbaProject::parse(&custom).expect("parses");
    assert_eq!(
        project.metadata().protection.state,
        ProtectionState::Protected(ProtectionFlags {
            user_protected: true,
            host_protected: false,
            vbe_protected: false,
        })
    );
    assert!(project.is_protected());
}

#[test]
fn malformed_protection_field_parses_and_locks_conservatively() {
    let bytes = VbaProjectBuilder::new()
        .with_protection(FixtureProtection::Unprotected)
        .with_module(FixtureModule::standard("M", "Attribute VB_Name = \"M\"\n"))
        .build()
        .expect("fixture");
    // Corrupt the hex digits of CMG inside the raw PROJECT stream bytes,
    // keeping the byte length unchanged so the CFB layout remains valid.
    let mut corrupted = bytes.clone();
    let marker = b"CMG=\"";
    let start = corrupted
        .windows(marker.len())
        .position(|window| window == marker)
        .expect("CMG present in PROJECT bytes")
        + marker.len();
    let quote = corrupted[start..]
        .iter()
        .position(|&byte| byte == b'"')
        .expect("closing quote");
    for byte in &mut corrupted[start..start + quote] {
        *byte = b'Z';
    }
    let project = VbaProject::parse(&corrupted).expect("parsing still succeeds");
    let protection = &project.metadata().protection;
    assert_eq!(protection.state, ProtectionState::Unknown);
    assert!(protection.decode_error.is_some());
    assert!(project.is_protected());
    assert!(matches!(
        project.ensure_executable(),
        Err(VbaError::ProtectedProject { .. })
    ));
}

#[test]
fn cfb_container_lists_and_extracts_streams() {
    let bytes = rich_builder().build().expect("fixture builds");
    let container = VbaContainer::open_default(&bytes).expect("container opens");
    let names: Vec<&str> = container
        .streams()
        .iter()
        .map(|info| info.name.as_str())
        .collect();
    assert_eq!(names, {
        let mut sorted = names.clone();
        sorted.sort();
        sorted
    });
    assert!(container.has_stream("project"), "case-insensitive fallback");
    assert!(container.has_stream("VBA/dir"));
    assert!(container.total_stream_bytes() > 0);
    assert!(container.storages().any(|storage| storage == "VBA"));
    assert!(container.stream("does-not-exist").is_none());
}

#[test]
fn malformed_cfb_inputs_produce_typed_errors() {
    let valid = VbaProjectBuilder::new()
        .with_module(FixtureModule::standard(
            "Module1",
            "Attribute VB_Name = \"Module1\"\n",
        ))
        .build()
        .expect("fixture");

    assert!(matches!(
        VbaProject::parse(b"not a cfb file"),
        Err(VbaError::NotCfb)
    ));
    assert!(matches!(
        VbaProject::parse(&[]),
        Err(VbaError::InvalidCfb { .. })
    ));

    // Truncating by 1 byte can leave only unused final-sector padding omitted,
    // which real-world Excel writers emit; dropping a whole sector must fail.
    for prefix_len in [
        0usize,
        7,
        8,
        64,
        511,
        512,
        valid.len() / 2,
        valid.len() - 512,
    ] {
        let truncated = &valid[..prefix_len];
        assert!(VbaProject::parse(truncated).is_err(), "prefix {prefix_len}");
    }
    let mut bad_magic = valid.clone();
    bad_magic[0] = 0;
    assert!(matches!(
        VbaProject::parse(&bad_magic),
        Err(VbaError::NotCfb)
    ));

    for (offset, value) in [(26usize, 9u8), (28, 0), (30, 0), (32, 0), (57, 0)] {
        let mut corrupt = valid.clone();
        corrupt[offset] = value;
        assert!(
            matches!(
                VbaProject::parse(&corrupt),
                Err(VbaError::InvalidCfb { .. })
            ),
            "header offset {offset}"
        );
    }

    let limits = Limits::default().with_max_archive_bytes(64);
    assert!(matches!(
        VbaProject::parse_with_limits(&valid, &limits),
        Err(VbaError::ProjectTooLarge { .. })
    ));
    let limits = Limits::default().with_max_archive_entries(2);
    assert!(matches!(
        VbaProject::parse_with_limits(&valid, &limits),
        Err(VbaError::TooManyEntries { .. })
    ));
    let limits = Limits::default().with_max_entry_bytes(16);
    assert!(matches!(
        VbaProject::parse_with_limits(&valid, &limits),
        Err(VbaError::StreamTooLarge { .. })
    ));
    let limits = Limits::default().with_max_uncompressed_bytes(16);
    assert!(matches!(
        VbaProject::parse_with_limits(&valid, &limits),
        Err(VbaError::TotalSizeExceeded { .. })
    ));
    let invalid_limits = Limits::default().with_max_vba_steps(0);
    assert!(matches!(
        VbaProject::parse_with_limits(&valid, &invalid_limits),
        Err(VbaError::InvalidLimits { .. })
    ));
}

fn open_cfb(bytes: Vec<u8>) -> cfb::CompoundFile<Cursor<Vec<u8>>> {
    cfb::CompoundFile::open(Cursor::new(bytes)).expect("fixture CFB reopens")
}

#[test]
fn missing_and_corrupt_streams_produce_typed_errors() {
    let valid = VbaProjectBuilder::new()
        .with_module(FixtureModule::standard(
            "Module1",
            "Attribute VB_Name = \"Module1\"\n",
        ))
        .build()
        .expect("fixture");

    let mut cfb = open_cfb(valid.clone());
    cfb.remove_stream("/PROJECT").expect("remove PROJECT");
    cfb.flush().expect("flush");
    let without_project = cfb.into_inner().into_inner();
    assert!(matches!(
        VbaProject::parse(&without_project),
        Err(VbaError::MissingProjectStream)
    ));

    let mut cfb = open_cfb(valid.clone());
    cfb.remove_stream("/VBA/dir").expect("remove dir");
    cfb.flush().expect("flush");
    let without_dir = cfb.into_inner().into_inner();
    assert!(matches!(
        VbaProject::parse(&without_dir),
        Err(VbaError::MissingDirStream)
    ));

    let mut cfb = open_cfb(valid.clone());
    cfb.remove_stream("/VBA/Module1").expect("remove module");
    cfb.flush().expect("flush");
    let without_module = cfb.into_inner().into_inner();
    assert!(matches!(
        VbaProject::parse(&without_module),
        Err(VbaError::ModuleStreamNotFound { .. })
    ));

    let mut cfb = open_cfb(valid);
    {
        let mut stream = cfb.open_stream("/VBA/Module1").expect("open module");
        stream.seek(SeekFrom::Start(0)).expect("seek");
        stream.write_all(&[0x02, 0x00]).expect("corrupt signature");
        stream.flush().expect("flush stream");
    }
    cfb.flush().expect("flush");
    let corrupt_module = cfb.into_inner().into_inner();
    assert!(matches!(
        VbaProject::parse(&corrupt_module),
        Err(VbaError::Compression { stream, .. }) if stream == "VBA/Module1"
    ));

    // Truncate/invalid compressed dir stream.
    let dir_fixture = VbaProjectBuilder::new()
        .with_module(FixtureModule::standard(
            "Module1",
            "Attribute VB_Name = \"Module1\"\n",
        ))
        .build()
        .expect("fixture");
    let mut cfb = open_cfb(dir_fixture);
    {
        let mut stream = cfb.open_stream("/VBA/dir").expect("open dir");
        stream.seek(SeekFrom::Start(0)).expect("seek");
        stream.write_all(&[0x01, 0x00, 0x00]).expect("corrupt dir");
        stream.flush().expect("flush stream");
    }
    cfb.flush().expect("flush");
    let corrupt_dir = cfb.into_inner().into_inner();
    assert!(matches!(
        VbaProject::parse(&corrupt_dir),
        Err(VbaError::Compression { stream, .. }) if stream == "VBA/dir"
    ));
}

fn dir_record(id: u16, data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&id.to_le_bytes());
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(data);
    out
}

#[test]
fn dir_parser_is_order_tolerant_and_skips_unknown_records() {
    let mut data = Vec::new();
    // PROJECTNAME appears before PROJECTCODEPAGE to exercise deferred decode.
    data.extend_from_slice(&dir_record(0x0004, b"LateCodePage"));
    // Unknown standard-framed record is skipped with a warning.
    data.extend_from_slice(&dir_record(0x7777, b"opaque"));
    // PROJECTCODEPAGE 1252.
    data.extend_from_slice(&dir_record(0x0003, &1252u16.to_le_bytes()));
    // PROJECTVERSION (Id + reserved 4 + major + minor).
    data.extend_from_slice(&0x0009u16.to_le_bytes());
    data.extend_from_slice(&4u32.to_le_bytes());
    data.extend_from_slice(&11u32.to_le_bytes());
    data.extend_from_slice(&2u16.to_le_bytes());
    // PROJECTMODULES with zero modules + PROJECTCOOKIE.
    data.extend_from_slice(&0x000Fu16.to_le_bytes());
    data.extend_from_slice(&2u32.to_le_bytes());
    data.extend_from_slice(&0u16.to_le_bytes());
    data.extend_from_slice(&dir_record(0x0013, &0xFFFFu16.to_le_bytes()));
    // PROJECTTERMINATOR + reserved.
    data.extend_from_slice(&0x0010u16.to_le_bytes());
    data.extend_from_slice(&0u32.to_le_bytes());
    let mut warnings = Vec::new();
    let parsed = parse_dir_stream(&data, &mut warnings).expect("parses out of order");
    assert_eq!(parsed.info.codepage, 1252);
    assert!(parsed.info.codepage_present);
    assert_eq!(parsed.info.name.as_deref(), Some("LateCodePage"));
    assert_eq!(parsed.info.version.expect("version").major, 11);
    assert!(
        warnings
            .iter()
            .any(|warning| warning.code == "vba.dir.unknown_record")
    );

    let truncated = &data[..data.len() - 2];
    assert!(matches!(
        parse_dir_stream(truncated, &mut Vec::new()),
        Err(VbaError::DirParse { .. })
    ));
    let no_terminator = &data[..data.len() - 6];
    assert!(matches!(
        parse_dir_stream(no_terminator, &mut Vec::new()),
        Err(VbaError::DirParse { .. })
    ));

    let mut unsupported = Vec::new();
    unsupported.extend_from_slice(&dir_record(0x0003, &9999u16.to_le_bytes()));
    unsupported.extend_from_slice(&0x000Fu16.to_le_bytes());
    unsupported.extend_from_slice(&2u32.to_le_bytes());
    unsupported.extend_from_slice(&0u16.to_le_bytes());
    unsupported.extend_from_slice(&dir_record(0x0013, &0xFFFFu16.to_le_bytes()));
    unsupported.extend_from_slice(&0x0010u16.to_le_bytes());
    unsupported.extend_from_slice(&0u32.to_le_bytes());
    assert!(matches!(
        parse_dir_stream(&unsupported, &mut Vec::new()),
        Err(VbaError::UnsupportedCodepage { codepage: 9999 })
    ));
}

#[test]
fn decompression_rejects_fuzz_like_mutations() {
    let source =
        b"Attribute VB_Name = \"Module1\"\r\nPublic Sub Test()\r\n    x = 1 + 2\r\nEnd Sub\r\n";
    let compressed = teburu_vba::compress(source);
    assert_eq!(
        decompress(&compressed, source.len()).expect("valid"),
        source
    );

    let mut state = 0x9E37_79B9_7F4A_7C15u64;
    let mut bytes = compressed.clone();
    for _ in 0..400 {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        let index = (state as usize) % bytes.len();
        bytes[index] ^= 1 << ((state >> 8) & 7);
        let _ = decompress(&bytes, source.len() * 2);
        let _ = decompress(&bytes, 0);
        bytes = compressed.clone();
    }
    for end in 0..compressed.len() {
        let _ = decompress(&compressed[..end], source.len() * 2);
    }
}

#[test]
fn project_parser_deterministic_pseudo_fuzz_never_panics() {
    let valid = rich_builder().build().expect("fixture builds");
    let mut state = 0xDEAD_BEEF_CAFE_BABEu64;
    let mut mutated = valid.clone();
    for iteration in 0..120 {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        let index = (state as usize) % mutated.len();
        mutated[index] ^= 1 << ((state >> 16) & 7);
        let _ = VbaProject::parse(&mutated);
        if iteration % 20 == 19 {
            mutated = valid.clone();
        }
    }
    for len in 0..64usize {
        let mut random = vec![0u8; len];
        for byte in &mut random {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            *byte = (state & 0xFF) as u8;
        }
        let _ = VbaProject::parse(&random);
    }
}

#[test]
fn project_text_parser_handles_crlf_and_unknown_fields() {
    let text = "ID=\"{X}\"\r\nModule=M1\r\nName=\"P\"\r\nCustom=Value\r\n[Workspace]\r\nM1=1,2\r\n";
    let (parsed, warnings) = parse_project_text(text);
    assert!(warnings.is_empty());
    assert_eq!(parsed.id.as_deref(), Some("{X}"));
    assert_eq!(parsed.name.as_deref(), Some("P"));
    assert_eq!(parsed.modules, vec!["M1".to_string()]);
    assert_eq!(parsed.workspace.len(), 1);
    assert_eq!(parsed.extra.len(), 1);
}

#[cfg(feature = "fixtures")]
#[test]
fn xlsm_builder_wraps_vba_project_verbatim() {
    let builder = rich_builder();
    let project_bytes = builder.build().expect("project fixture");
    let xlsm = teburu_vba::build_minimal_xlsm(&project_bytes).expect("xlsm fixture");
    let mut archive = zip::ZipArchive::new(Cursor::new(xlsm)).expect("valid zip");
    let mut names: Vec<String> = archive
        .file_names()
        .map(|result| result.expect("entry name").into_owned())
        .collect();
    names.sort();
    assert_eq!(
        names,
        vec![
            "[Content_Types].xml",
            "_rels/.rels",
            "xl/_rels/workbook.xml.rels",
            "xl/vbaProject.bin",
            "xl/workbook.xml",
            "xl/worksheets/sheet1.xml",
        ]
    );
    let mut content_types = String::new();
    archive
        .by_name("[Content_Types].xml")
        .expect("content types")
        .read_to_string(&mut content_types)
        .expect("utf8");
    assert!(content_types.contains("application/vnd.ms-excel.sheet.macroEnabled.main+xml"));
    assert!(content_types.contains("application/vnd.ms-office.vbaProject"));
    let mut workbook_rels = String::new();
    archive
        .by_name("xl/_rels/workbook.xml.rels")
        .expect("rels")
        .read_to_string(&mut workbook_rels)
        .expect("utf8");
    assert!(workbook_rels.contains("relationships/vbaProject"));
    let mut embedded = Vec::new();
    archive
        .by_name("xl/vbaProject.bin")
        .expect("vbaProject.bin")
        .read_to_end(&mut embedded)
        .expect("read");
    assert_eq!(embedded, project_bytes);
    let project = VbaProject::parse(&embedded).expect("embedded project parses");
    assert_eq!(project.modules().len(), 4);

    let via_builder = builder.build_xlsm().expect("builder xlsm");
    let mut archive = zip::ZipArchive::new(Cursor::new(via_builder)).expect("valid zip");
    let mut embedded_via_builder = Vec::new();
    archive
        .by_name("xl/vbaProject.bin")
        .expect("vbaProject.bin")
        .read_to_end(&mut embedded_via_builder)
        .expect("read");
    assert!(VbaProject::parse(&embedded_via_builder).is_ok());
}

#[test]
fn wild_corpus_vba_project_parses_read_only() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/wild/demo-set-1/excelize/raw/vbaProject.bin");
    let Ok(bytes) = std::fs::read(&path) else {
        return;
    };
    let project = VbaProject::parse(&bytes).expect("wild raw vbaProject parses");
    assert!(project.streams().iter().any(|info| info.name == "PROJECT"));
    assert!(project.streams().iter().any(|info| info.name == "VBA/dir"));
}

#[cfg(feature = "fixtures")]
#[test]
fn wild_shift_jis_xlsm_extracts_and_parses() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/wild/demo-set-1/calamine/vba_shift_jis.xlsm");
    let Ok(bytes) = std::fs::read(&path) else {
        return;
    };
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).expect("wild zip");
    let mut project_bytes = Vec::new();
    archive
        .by_name("xl/vbaProject.bin")
        .expect("vbaProject.bin in wild xlsm")
        .read_to_end(&mut project_bytes)
        .expect("read");
    let project = VbaProject::parse(&project_bytes).expect("wild shift-jis project parses");
    assert_eq!(project.metadata().codepage, 932);
    assert!(project.module("testVBA").is_some());
    let module = project.module("testVBA").expect("module");
    assert!(!module.source.is_empty());
    assert!(!project.is_protected());
}

#[test]
fn sandbox_module_copy_preserves_other_modules_and_original_source() {
    let bytes = rich_builder().build().expect("fixture builds");
    let project = VbaProject::parse(&bytes).expect("fixture parses");
    let source = "Public Sub Changed()\r\nEnd Sub\r\n";
    let copy = project
        .with_module_source("module1", source.into(), None)
        .unwrap();
    let module = copy.module("Module1").unwrap();
    assert_eq!(module.source, source);
    assert_eq!(module.procedures[0].name, "Changed");
    assert_eq!(module.kind, ModuleKind::Standard);
    assert_eq!(copy.module("Class1"), project.module("Class1"));
    assert_ne!(project.module("Module1").unwrap().source, source);
    assert!(
        project
            .with_module_source("Missing", String::new(), None)
            .is_err()
    );
}
