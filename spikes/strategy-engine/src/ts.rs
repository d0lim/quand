use oxc::{
    allocator::Allocator, codegen::Codegen, parser::Parser, semantic::SemanticBuilder,
    span::SourceType, transformer::{TransformOptions, Transformer},
};
use std::path::Path;

pub fn to_js(src: &str) -> Result<String, String> {
    let alloc = Allocator::default();
    let ret = Parser::new(&alloc, src, SourceType::ts()).parse();
    if !ret.diagnostics.is_empty() {
        return Err(ret.diagnostics.into_iter().map(|d| format!("{:?}", d.with_source_code(src.to_string()))).collect());
    }
    let mut program = ret.program;
    let scoping = SemanticBuilder::new().with_enum_eval(true).build(&program).semantic.into_scoping();
    let opts = TransformOptions::from_target("es2022").unwrap();
    let r = Transformer::new(&alloc, Path::new("strategy.ts"), &opts).build_with_scoping(scoping, &mut program);
    if !r.diagnostics.is_empty() {
        return Err(format!("{:?}", r.diagnostics));
    }
    Ok(Codegen::new().build(&program).code)
}
