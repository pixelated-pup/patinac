use inkwell::{IntPredicate, llvm_sys::LLVMCallConv, types::FunctionType, values::FunctionValue};
use irs::ty::Param;

use crate::{CodegenState, abi::FuncSig, builder::Builder, func::funcs::func};

// TODO: attrs

pub fn malloc<'ext, 'ctx>(
    state: &CodegenState<'ext, 'ctx>,
    bldr: &Builder<'ext, 'ctx>,
) -> FunctionValue<'ctx> {
    let c_malloc = extern_func(
        state,
        "malloc",
        bldr.ty_ptr().fn_type(&[bldr.ty_i64().into()], false),
    );

    let sig = || {
        FuncSig::patina(
            state.ty_ctx,
            &[Param {
                ty: state.ty_ctx.uint(),
                mutable: false,
            }],
            state.ty_ctx.ptr(),
            false,
        )
    };

    func(
        state,
        bldr,
        &symbol("malloc"),
        sig,
        |_, [size], [entry_block, panic_block, ret_block]| {
            bldr.position_after(entry_block);
            let ptr = bldr
                .call(c_malloc, None, &[size])
                .unwrap()
                .into_pointer_value();
            let is_null = bldr.cmp_int(IntPredicate::EQ, ptr, bldr.const_ptr_null());
            bldr.br_cond(is_null, panic_block, ret_block);

            bldr.position_after(panic_block);
            bldr.panic("allocation failed");

            bldr.position_after(ret_block);
            bldr.ret(ptr);
        },
    )
}

pub(crate) fn free<'ext, 'ctx>(
    state: &CodegenState<'ext, 'ctx>,
    bldr: &Builder<'ext, 'ctx>,
) -> FunctionValue<'ctx> {
    extern_func(
        state,
        "free",
        bldr.ty_void().fn_type(&[bldr.ty_ptr().into()], false),
    )
}

pub(crate) fn printf<'ext, 'ctx>(
    state: &CodegenState<'ext, 'ctx>,
    bldr: &Builder<'ext, 'ctx>,
) -> FunctionValue<'ctx> {
    extern_func(
        state,
        "printf",
        bldr.ty_i32().fn_type(&[bldr.ty_ptr().into()], true),
    )
}

pub(crate) fn panic<'ext, 'ctx>(
    state: &CodegenState<'ext, 'ctx>,
    bldr: &Builder<'ext, 'ctx>,
) -> FunctionValue<'ctx> {
    let abort = extern_func(state, "abort", bldr.ty_void().fn_type(&[], false));

    let sig = || {
        FuncSig::patina(
            state.ty_ctx,
            &[Param {
                ty: state.ty_ctx.ptr(),
                mutable: false,
            }],
            state.ty_ctx.unit(),
            false,
        )
    };

    func(
        state,
        bldr,
        &symbol("panic"),
        sig,
        |_, [msg], [entry_block]| {
            bldr.position_after(entry_block);
            bldr.call(printf(state, bldr), None, &[msg]);
            bldr.call(abort, None, &[]);
            bldr.unreachable();
        },
    )
}

fn extern_func<'ext, 'ctx>(
    state: &CodegenState<'ext, 'ctx>,
    name: &str,
    ty: FunctionType<'ctx>,
) -> FunctionValue<'ctx> {
    if let Some(func) = state.module.get_function(name) {
        return func;
    }
    let func = state.module.add_function(name, ty, None);
    func.set_call_conventions(LLVMCallConv::LLVMCCallConv as u32);
    func
}

fn symbol(name: &str) -> String {
    format!("_PNR4_ptn{}{name}", name.len())
}
