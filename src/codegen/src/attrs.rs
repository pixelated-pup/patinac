use inkwell::{
    attributes::{Attribute, AttributeLoc},
    values::FunctionValue,
};

use crate::{
    CodegenState,
    abi::{FuncSig, ParamAttrs, PassMode},
};

macro_rules! simple_attrs {
    ($($name:ident)+) => {
        $(
            pub fn $name(&self) -> Attribute {
                self.ctx
                    .create_enum_attribute(attr_id(stringify!($name)), 0)
            }
        )+
    };
}

#[derive(Copy, Clone)]
#[repr(u8)]
pub enum AllocKind {
    Alloc = 1 << 0,
    Realloc = 1 << 1,
    Free = 1 << 2,
    Uninitialized = 1 << 3,
    Zeroed = 1 << 4,
    Aligned = 1 << 5,
}

impl<'ctx> CodegenState<'_, 'ctx> {
    simple_attrs! {
        nofree
        noalias
        noundef
        nonnull
        readonly
        writeable
        zeroext
        dead_on_return
        noreturn
        nounwind
    }

    pub fn sret(&self, size: u32) -> Attribute {
        // TODO: Use b8 instead of i8?
        self.ctx
            .create_type_attribute(attr_id("sret"), self.ty_i8().array_type(size).into())
    }

    pub fn byval(&self, size: u32) -> Attribute {
        // TODO: Use b8 instead of i8?
        self.ctx
            .create_type_attribute(attr_id("byval"), self.ty_i8().array_type(size).into())
    }

    pub fn align(&self, align: u32) -> Attribute {
        self.ctx
            .create_enum_attribute(attr_id("align"), align.into())
    }

    pub fn allockind(&self, kinds: &[AllocKind]) -> Attribute {
        let val = kinds.iter().fold(0, |acc, kind| acc | *kind as u64);
        self.ctx.create_enum_attribute(attr_id("allockind"), val)
    }

    // const CapturesNone     = 0b111;
    // const CapturesAddress  = 0b110;
    // const CapturesReadOnly = 0b100;

    pub fn apply_attrs(&self, func: FunctionValue<'ctx>, abi: &FuncSig) {
        let ret_layout = self.ty_ctx.layout_of(abi.ret.ty);
        if ret_layout.uninhabited {
            func.add_attribute(AttributeLoc::Function, self.noreturn());
        }
        func.add_attribute(AttributeLoc::Function, self.nounwind());

        let mut i = 0;
        let mut apply = |attrs: ParamAttrs| {
            attrs.apply(self, func, AttributeLoc::Param(i));
            i += 1;
            i - 1
        };

        match abi.ret.mode {
            PassMode::Direct(attrs) => attrs.apply(self, func, AttributeLoc::Return),
            PassMode::Pointer(attrs) => {
                let i = apply(attrs);
                func.add_attribute(AttributeLoc::Param(i), self.align(ret_layout.align));
                func.add_attribute(AttributeLoc::Param(i), self.sret(ret_layout.size));
                func.add_attribute(AttributeLoc::Param(i), self.writeable());
            }
            _ => {}
        }

        for param in &abi.params {
            match param.mode {
                PassMode::Ignore => {}
                PassMode::Direct(attrs) => {
                    apply(attrs);
                }
                PassMode::Pointer(attrs) => {
                    let i = apply(attrs);
                    let layout = self.ty_ctx.layout_of(param.ty);
                    func.add_attribute(AttributeLoc::Param(i), self.align(layout.align));
                    func.add_attribute(AttributeLoc::Param(i), self.dead_on_return());
                }
                PassMode::Stack(attrs) => {
                    let i = apply(attrs);
                    let layout = self.ty_ctx.layout_of(param.ty);
                    func.add_attribute(AttributeLoc::Param(i), self.align(layout.align));
                    func.add_attribute(AttributeLoc::Param(i), self.byval(layout.size));
                }
            }
        }
    }
}

fn attr_id(name: &str) -> u32 {
    let id = Attribute::get_named_enum_kind_id(name);
    assert_ne!(id, 0);
    id
}
