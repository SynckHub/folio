//! What the script of a web page calls.

use wasm_bindgen::prelude::*;

use crate::Reading;

#[wasm_bindgen]
pub struct Reader(Reading);

fn problem(message: String) -> JsError {
    JsError::new(&message)
}

#[wasm_bindgen]
impl Reader {
    #[wasm_bindgen(constructor)]
    pub fn new(bytes: &[u8]) -> Result<Reader, JsError> {
        Reading::open(bytes).map(Self).map_err(problem)
    }

    /// `[{name, kind: "document" | "slides" | "sheet", support}]`
    pub fn parts(&self) -> String {
        self.0.list()
    }

    pub fn pdf(&self, index: usize) -> Result<Vec<u8>, JsError> {
        self.0.pdf(index).map_err(problem)
    }

    /// `{html, leftOut}`
    pub fn sheet(&self, index: usize) -> Result<String, JsError> {
        let page = self.0.sheet(index).map_err(problem)?;
        Ok(serde_json::json!({"html": page.html, "leftOut": page.left_out}).to_string())
    }
}
