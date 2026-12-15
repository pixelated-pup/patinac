use ident::Ident;
use inkwell::{
    types::{BasicType, FunctionType},
    values::{FunctionValue, PointerValue},
};

use irs::ty::{DefId, FieldId, Param, TyContext, TyId};

use crate::{
    CodegenState,
    abi::FuncSig,
    builder::Builder,
    func::funcs::{func, runtime},
};

fn drop_func_sig(ty_ctx: &TyContext) -> FuncSig {
    FuncSig::patina(
        ty_ctx,
        &[Param {
            ty: ty_ctx.ptr(),
            mutable: false,
        }],
        ty_ctx.unit(),
        false,
    )
}

fn copy_func_sig(ty_ctx: &TyContext) -> FuncSig {
    let ptr_param = Param {
        ty: ty_ctx.ptr(),
        mutable: false,
    };
    FuncSig::patina(ty_ctx, &[ptr_param, ptr_param], ty_ctx.unit(), false)
}

fn equals_func_sig(ty_ctx: &TyContext) -> FuncSig {
    let ptr_param = Param {
        ty: ty_ctx.ptr(),
        mutable: false,
    };
    FuncSig::patina(ty_ctx, &[ptr_param, ptr_param], ty_ctx.bool(), false)
}

pub(crate) fn fields_drop<'ext, 'ctx, 'fields>(
    state: &CodegenState<'ext, 'ctx>,
    bldr: &Builder<'ext, 'ctx>,
    ty: TyId,
    fields: impl IntoIterator<Item = (FieldId, &'fields TyId)>,
) -> FunctionValue<'ctx> {
    func(
        state,
        bldr,
        &mangle::assoc_item_symbol(state.pkg, state.ty_ctx, ty, Ident::new("_drop")),
        || drop_func_sig(state.ty_ctx),
        |_, [base], [entry_block]| {
            bldr.position_after(entry_block);
            // Drop each field.
            for (id, &field_ty) in fields.into_iter() {
                let field_ptr = bldr.field(ty, base, id);
                bldr.drop(field_ty, field_ptr);
            }
            bldr.ret_void();
        },
    )
}

pub(crate) fn fields_copy<'ext, 'ctx, 'fields>(
    state: &CodegenState<'ext, 'ctx>,
    bldr: &Builder<'ext, 'ctx>,
    ty: TyId,
    fields: impl IntoIterator<Item = (FieldId, &'fields TyId)>,
) -> FunctionValue<'ctx> {
    func(
        state,
        bldr,
        &mangle::assoc_item_symbol(state.pkg, state.ty_ctx, ty, Ident::new("_copy")),
        || copy_func_sig(state.ty_ctx),
        |_, [dst, src], [entry_block]| {
            bldr.position_after(entry_block);

            // TODO: Remove bldr use of trivial?
            if bldr.ty_ctx.is_trivial(ty) {
                bldr.memcpy(ty, dst, src);
            } else {
                // If the fields aren't all trivial, we need to copy each one individually.
                for (id, &field_ty) in fields.into_iter() {
                    let dst = bldr.field(ty, dst, id);
                    let src = bldr.field(ty, src, id);

                    bldr.copy(field_ty, dst, src);
                }
            }
            bldr.ret_void();
        },
    )
}

pub(crate) fn fields_equals<'ext, 'ctx, 'fields>(
    state: &CodegenState<'ext, 'ctx>,
    bldr: &Builder<'ext, 'ctx>,
    ty: TyId,
    fields: impl IntoIterator<Item = (FieldId, &'fields TyId)>,
) -> FunctionValue<'ctx> {
    func(
        state,
        bldr,
        &mangle::assoc_item_symbol(state.pkg, state.ty_ctx, ty, Ident::new("_eq")),
        || equals_func_sig(state.ty_ctx),
        |func, [lhs, rhs], [entry_block, ne_block]| {
            bldr.position_after(entry_block);

            for (id, &field_ty) in fields.into_iter() {
                let lhs = bldr.field(ty, lhs, id);
                let lhs = bldr.read(field_ty, lhs);

                let rhs = bldr.field(ty, rhs, id);
                let rhs = bldr.read(field_ty, rhs);

                // If the fields are equal, continue to a new block for the next comparison, else branch to the not-equal block.
                let equal = bldr.equals(field_ty, lhs, rhs);
                let eq_block = bldr.add_block(func);
                bldr.br_cond(equal, eq_block, ne_block);
                bldr.position_after(eq_block);
            }

            bldr.ret(bldr.const_bool(true));

            ne_block.move_after(bldr.curr_block()).unwrap();
            bldr.position_after(ne_block);
            bldr.ret(bldr.const_bool(false));
        },
    )
}

pub(crate) fn closure_drop<'ext, 'ctx>(
    state: &CodegenState<'ext, 'ctx>,
    bldr: &Builder<'ext, 'ctx>,
    body: DefId,
    env_ty: TyId,
) -> FunctionValue<'ctx> {
    func(
        state,
        bldr,
        &mangle::nested_item_symbol(state.pkg, state.ty_ctx, body, Ident::new("_drop")),
        || drop_func_sig(state.ty_ctx),
        |_, [closure], [entry_block]| {
            bldr.position_after(entry_block);

            // Get the environment.
            let env = bldr.load(bldr.ty_ptr(), closure);
            bldr.drop(env_ty, env.into_pointer_value());
            bldr.call(runtime::free(state, bldr), None, &[env.into()]);

            bldr.ret_void();
        },
    )
}

pub(crate) fn closure_copy<'ext, 'ctx>(
    state: &CodegenState<'ext, 'ctx>,
    bldr: &Builder<'ext, 'ctx>,
    body: DefId,
    env_ty: TyId,
) -> FunctionValue<'ctx> {
    func(
        state,
        bldr,
        &mangle::nested_item_symbol(state.pkg, state.ty_ctx, body, Ident::new("_copy")),
        || copy_func_sig(state.ty_ctx),
        |_, [dst, src]: [PointerValue<'ctx>; _], [entry_block]| {
            bldr.position_after(entry_block);

            todo!("Rewrite");
            // let ty = bldr.ty_closure();

            // // Copy the source into the destination as-is.
            // let size = ty.size_of().unwrap();
            // bldr.memcpy(dst, 8, src, 8, size).unwrap();

            // // Allocate the new environment.
            // let dst_env = bldr.malloc(env_ty);

            // // Get the source environment.
            // let src_env = bldr.load(bldr.ty_ptr(), src);

            // // Copy the environment.
            // bldr.copy(env_ty, dst_env, src_env);

            // // Store the new environment.
            // let env_ptr = bldr.struct_gep(ty, dst, 1, "").unwrap();
            // bldr.store(env_ptr, dst_env);

            bldr.ret_void();
        },
    )
}
