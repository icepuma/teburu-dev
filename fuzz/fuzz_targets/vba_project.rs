#![no_main]

use libfuzzer_sys::fuzz_target;
use teburu_vba::{ParserLimits, VbaProject, forms::parse_project_forms, parse_project_modules};

fuzz_target!(|data: &[u8]| {
    let Ok(project) = VbaProject::parse(data) else {
        return;
    };
    let _ = parse_project_forms(&project);
    let _ = parse_project_modules(&project, &ParserLimits::default());
});
