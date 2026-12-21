use super::*;

pub(super) struct MemoriesUi {
    pub input: Entity<TextareaState>,
    pub text: String,
    pub saved: String,
    pub owner: Option<(Target,String)>,
    pub uncertain: bool,
}
impl MemoriesUi {
    pub fn new(window: &mut Window, cx: &mut Context<super::OrdinaryCodeView>) -> Self {
        Self { input:cx.new(|cx|TextareaState::new(window,cx).auto_grow(2,6).placeholder("Workspace memories")),text:String::new(),saved:String::new(),owner:None,uncertain:false }
    }
    pub fn dirty(&self)->bool {self.text!=self.saved}
}
