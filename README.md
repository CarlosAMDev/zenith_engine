# Zenith Browser Engine

A lightweight, multithreaded rendering and scripting layout engine written in Rust.

Zenith is organized as a Cargo workspace containing the following crates:
*   **`html_parser`**: HTML tokenizer and tree constructor that builds a dynamic DOM tree.
*   **`browser_js`**: JavaScript integration utilizing `rquickjs` (QuickJS bindings) that exposes DOM mutation handles, event listeners, and standard browser APIs.
*   **`browser_core`**: The layout core which handles network fetches, CSS parsing, style resolution, block layout positioning, `DisplayList` layers, and a hit-testing engine.
*   **`browser_gpu`**: GPU composition engine utilizing `wgpu` and `winit` to render draw commands, implementing a high-performance composition scroll system using offscreen render targets.

---

## 🚀 Key Features

*   **7-Step Lifecycle**: Network Fetch -> DOM Parsing -> JS Evaluation -> CSS Resolution -> Layout Calculation -> DisplayList Paint -> GPU composition.
*   **Async Multi-threaded Composition**: Decouples the graphics compositor thread (Main) from the heavy parsing, layout, and JS thread (Logic Thread).
*   **Reactive JS bindings**: Exposes `console`, `document.getElementById`, `element.style.backgroundColor`, `element.textContent`, and global `fetch()` return promise hooks to QuickJS.
*   **Recursive Hit-Testing & Event Bubbling**:
    - Extends the engine with a dedicated `hit_testing` module in `browser_core` which traverses the paint-ordered `LayoutTree` to find the exact node corresponding to a mouse click coordinate.
    - Exposes a native `addEventListener(type, callback)` method to the JavaScript environment via QuickJS.
    - Captures mouse clicks on the window, performs hit-testing on the layout tree, and bubbles the click events up the DOM tree, executing registered JavaScript handlers asynchronously.
*   **Offscreen Composition Scroll (60 FPS scrolling)**:
    - Moves away from cleaning and re-rasterizing the full text/rectangle DisplayList on the CPU for every scroll offset change.
    - Rasterizes the complete layout tree onto a dynamic offscreen texture (Render Target) *only* when the document structure changes (e.g., resizing or DOM modifications).
    - Renders scroll offsets at 60 FPS by drawing a full-screen quad composed of the offscreen texture using a post-processing WGSL shader with vertical translation offsets (`v_min`, `v_max`).
    - Eliminates CPU-side clipping calculations and instanced mesh buffer recreation during scroll loops.

---

## 🏗️ Architecture & Interaction Flow

The engine divides logic and drawing into two asynchronous execution environments:

```
                  +-------------------------------------------+
                  |               LOGIC THREAD                |
                  +-------------------------------------------+
                     |                     ^               |
            1. Parse |          4. Bubble  | JS Event      | 2. Re-layout
             to DOM  |             Event   | Handlers      |    & Style
                     v                     |               v
              [ DOM Tree ]            [ Hit Test ]--->[ LayoutTree ]
                     |                                     |
                     |                                     | 3. Create
                     |                                     |    Layers
                     |                                     v
                     +-------------------------------->[ DisplayList ]
                                                           |
                                                           | 5. Update DL
                                                           v
                  +-------------------------------------------+
                  |               MAIN THREAD (GPU)           |
                  +-------------------------------------------+
                  |                                           |
                  |     +-------------------------------+     |
                  |     |       Offscreen Texture       |     |
                  |     | (Rasterizes Rects & Glyphs)   |     |
                  |     +-------------------------------+     |
                  |                     |                     |
                  |                     | 6. Compose (Quad)   |
                  |                     v with translation    |
                  |               [ GPU Screen ]              |
                  +-------------------------------------------+
```

1. **Logic Thread (JS Engine & Layout)**:
   - Parses the downloaded HTML markup into a dynamic DOM tree.
   - Evaluates embedded scripts in a QuickJS context. JavaScript can register click event handlers using `element.addEventListener('click', callback)`.
   - Resolves style rules and computes layout dimensions, creating the structured `DisplayList`.
   - When a mouse click is received, performs a recursive hit test on the paint-ordered layout tree and bubbles the event upward, executing matching JS callbacks.
2. **Main Thread (GPU Compositor)**:
   - Listens for asynchronous `DisplayList` updates from the logic thread.
   - Creates a rendering target texture with a height mapping to the full document layout `(doc_height).max(viewport_height)`.
   - Rasterizes all boxes and text glyphs once onto the offscreen target using WGPU instanced mesh render passes.
   - Listens for winit scroll actions and interpolates target positions.
   - On frame updates, runs a highly efficient composition pass to display the offscreen texture mapped to the viewport's vertical window using a custom WGSL shader.

---

## 🛠️ How to Run

1. **Clone the Repository**:
   ```bash
   git clone git@github.com:CarlosAMDev/zenith_engine.git
   cd zenith_engine
   ```
2. **Run with Local Test Page**:
   ```bash
   cargo run --bin browser_gpu -- test.html
   ```
3. **Run with Network HTTPS Page**:
   ```bash
   cargo run --bin browser_gpu -- https://httpbin.org/robots.txt
   ```
4. **Run Tests**:
   Ensure all logic, parser, and composition tests pass:
   ```bash
   cargo test
   ```
