use inkwell::{
    AddressSpace,
    types::{BasicType as _, BasicTypeEnum, FloatType, IntType, PointerType, StructType, VoidType},
};

use crate::func::FuncContext;

impl<'st, 'ext, 'ctx> FuncContext<'st, 'ext, 'ctx> {
    pub fn ty_i64(&self) -> IntType<'ctx> {
        self.state.ctx.i64_type()
    }

    pub fn ty_i32(&self) -> IntType<'ctx> {
        self.state.ctx.i32_type()
    }

    pub fn ty_i16(&self) -> IntType<'ctx> {
        self.state.ctx.i16_type()
    }

    pub fn ty_i8(&self) -> IntType<'ctx> {
        self.state.ctx.i8_type()
    }

    pub fn ty_double(&self) -> FloatType<'ctx> {
        self.state.ctx.f64_type()
    }

    pub fn ty_bool(&self) -> IntType<'ctx> {
        self.state.ctx.bool_type()
    }

    pub fn ty_unit(&self) -> StructType<'ctx> {
        self.ty_struct(&[])
    }

    pub fn ty_ptr(&self) -> PointerType<'ctx> {
        self.state.ctx.ptr_type(AddressSpace::default())
    }

    pub fn ty_b8(&self) -> ! {
        todo!("Byte type (blocked on https://github.com/TheDan64/inkwell/issues/748)")
    }

    pub fn ty_void(&self) -> VoidType<'ctx> {
        self.state.ctx.void_type()
    }

    pub fn ty_struct(&self, field_tys: &[BasicTypeEnum<'ctx>]) -> StructType<'ctx> {
        self.state.ctx.struct_type(field_tys, false)
    }

    pub fn ty_closure(&self) -> BasicTypeEnum<'ctx> {
        self.ty_struct(&[
            // Drop, Copy, Environment. Null if no captures.
            self.ty_ptr().into(),
            // Function.
            self.ty_ptr().into(),
        ])
        .as_basic_type_enum()
    }
}
