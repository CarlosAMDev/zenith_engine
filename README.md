# Zenith Browser Engine

A lightweight, multithreaded rendering and scripting layout engine written in Rust.

Zenith is organized as a Cargo workspace containing the following crates:
*   **`html_parser`**: HTML tokenizer and tree constructor that builds a dynamic DOM tree.
*   **`browser_js`**: JavaScript integration utilizing `rquickjs` (QuickJS bindings) that exposes DOM mutation handles and standard browser APIs.
*   **`browser_core`**: The layout core which handles network fetches, CSS parsing, style resolution, block layout positioning, and `DisplayList` command generation.
*   **`browser_gpu`**: GPU composition engine utilizing `wgpu` and `winit` to render draw commands, supporting smooth vertical scrolling, clipping, and font-rendering.

---

## 🚀 Key Features

*   **7-Step Lifecycle**: Network Fetch -> DOM Parsing -> JS Evaluation -> CSS Resolution -> Layout Calculation -> DisplayList Paint -> GPU composition.
*   **Async Multi-threaded Composition**: Decouples the graphics compositor thread (Main) from the heavy parsing, layout, and JS thread (Logic Thread).
*   **Reactive JS bindings**: Exposes `console`, `document.getElementById`, `element.style.backgroundColor`, `element.textContent`, and global `fetch()` return promise hooks to QuickJS.
*   **Smooth Scroll & Clipping**: High-frequency hardware rendering with scroll interpolation and viewport clipping.

---

## 🛠️ How to Run

1.  **Clone the Repository**:
    ```bash
    git clone git@github.com:CarlosAMDev/zenith_engine.git
    cd zenith_engine
    ```
2.  **Run with Local Test Page**:
    ```bash
    cargo run --bin browser_gpu -- test.html
    ```
3.  **Run with Network HTTPS Page**:
    ```bash
    cargo run --bin browser_gpu -- https://httpbin.org/robots.txt
    ```
