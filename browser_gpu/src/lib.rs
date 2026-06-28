use std::sync::Arc;
use std::rc::Rc;
use std::cell::RefCell;
use winit::application::ApplicationHandler;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::window::{Window, WindowId};
use winit::event::WindowEvent;
use browser_core::{DisplayList, DisplayCommand};

/// Estructura de vértice básica para un Quad estático.
#[repr(C)]
#[derive(Copy, Clone, Debug, bytemuck::Pod, bytemuck::Zeroable)]
struct Vertex {
    position: [f32; 2],
}

impl Vertex {
    fn desc() -> wgpu::VertexBufferLayout<'static> {
        wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<Vertex>() as wgpu::BufferAddress,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &[
                wgpu::VertexAttribute {
                    offset: 0,
                    shader_location: 0,
                    format: wgpu::VertexFormat::Float32x2,
                },
            ],
        }
    }
}

/// Quad estático unitario compuesto por 2 triángulos (6 vértices).
const VERTICES: &[Vertex] = &[
    Vertex { position: [0.0, 0.0] }, // Superior izquierdo
    Vertex { position: [0.0, 1.0] }, // Inferior izquierdo
    Vertex { position: [1.0, 0.0] }, // Superior derecho
    Vertex { position: [1.0, 0.0] }, // Superior derecho
    Vertex { position: [0.0, 1.0] }, // Inferior izquierdo
    Vertex { position: [1.0, 1.0] }, // Inferior derecho
];

/// Datos de instancia para cada rectángulo en la DisplayList.
#[repr(C)]
#[derive(Copy, Clone, Debug, bytemuck::Pod, bytemuck::Zeroable)]
struct RectInstance {
    position: [f32; 2],
    size: [f32; 2],
    color: [f32; 4],
}

impl RectInstance {
    fn desc() -> wgpu::VertexBufferLayout<'static> {
        wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<RectInstance>() as wgpu::BufferAddress,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &[
                // position: @location(1)
                wgpu::VertexAttribute {
                    offset: 0,
                    shader_location: 1,
                    format: wgpu::VertexFormat::Float32x2,
                },
                // size: @location(2)
                wgpu::VertexAttribute {
                    offset: 8,
                    shader_location: 2,
                    format: wgpu::VertexFormat::Float32x2,
                },
                // color: @location(3)
                wgpu::VertexAttribute {
                    offset: 16,
                    shader_location: 3,
                    format: wgpu::VertexFormat::Float32x4,
                },
            ],
        }
    }
}

/// Datos de instancia para cada glifo de texto en la DisplayList.
#[repr(C)]
#[derive(Copy, Clone, Debug, bytemuck::Pod, bytemuck::Zeroable)]
struct TextInstance {
    position: [f32; 2],
    size: [f32; 2],
    uv_min: [f32; 2],
    uv_max: [f32; 2],
    color: [f32; 4],
}

impl TextInstance {
    fn desc() -> wgpu::VertexBufferLayout<'static> {
        wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<TextInstance>() as wgpu::BufferAddress,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &[
                // position: @location(1)
                wgpu::VertexAttribute {
                    offset: 0,
                    shader_location: 1,
                    format: wgpu::VertexFormat::Float32x2,
                },
                // size: @location(2)
                wgpu::VertexAttribute {
                    offset: 8,
                    shader_location: 2,
                    format: wgpu::VertexFormat::Float32x2,
                },
                // uv_min: @location(3)
                wgpu::VertexAttribute {
                    offset: 16,
                    shader_location: 3,
                    format: wgpu::VertexFormat::Float32x2,
                },
                // uv_max: @location(4)
                wgpu::VertexAttribute {
                    offset: 24,
                    shader_location: 4,
                    format: wgpu::VertexFormat::Float32x2,
                },
                // color: @location(5)
                wgpu::VertexAttribute {
                    offset: 32,
                    shader_location: 5,
                    format: wgpu::VertexFormat::Float32x4,
                },
            ],
        }
    }
}

/// Estructura de Uniforms Globales con la matriz de vista-proyección.
#[repr(C)]
#[derive(Copy, Clone, Debug, bytemuck::Pod, bytemuck::Zeroable)]
struct Globals {
    view_proj: [[f32; 4]; 4],
}

/// Crea una matriz de vista-proyección 2D que mapea coordenadas de pixel con scroll a coordenadas NDC [-1.0, 1.0].
fn create_view_proj(width: f32, height: f32, scroll_y: f32) -> [[f32; 4]; 4] {
    let w = width;
    let h = height;
    let trans_y = (2.0 * scroll_y / h) + 1.0;
    [
        [2.0 / w, 0.0, 0.0, 0.0],
        [0.0, -2.0 / h, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [-1.0, trans_y, 0.0, 1.0],
    ]
}

/// Información geométrica y de mapeado de texturas para un glifo individual.
#[derive(Debug, Copy, Clone)]
struct GlyphInfo {
    uv_min: [f32; 2],
    uv_max: [f32; 2],
    width: f32,
    height: f32,
    bearing_x: f32,
    bearing_y: f32,
    advance: f32,
}

/// Administrador del Atlas de Textura de Fuentes usando `fontdue`.
struct FontAtlas {
    font: fontdue::Font,
    texture: wgpu::Texture,
    #[allow(dead_code)]
    texture_view: wgpu::TextureView,
    #[allow(dead_code)]
    sampler: wgpu::Sampler,
    bind_group: wgpu::BindGroup,
    
    // Estado interno de empaquetado del atlas
    atlas_size: u32,
    glyphs: std::collections::HashMap<(char, u32), GlyphInfo>,
    next_x: u32,
    next_y: u32,
    row_height: u32,
}

impl FontAtlas {
    /// Inicializa el Atlas de fuentes y sus recursos asociados en la GPU.
    fn new(device: &wgpu::Device, bind_group_layout: &wgpu::BindGroupLayout, font_bytes: Vec<u8>) -> Self {
        let font = fontdue::Font::from_bytes(font_bytes, fontdue::FontSettings::default()).unwrap();
        let atlas_size = 512;
        
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("Font Atlas Texture"),
            size: wgpu::Extent3d {
                width: atlas_size,
                height: atlas_size,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R8Unorm, // 1 byte de cobertura por pixel
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        
        let texture_view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("Font Atlas Sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Font Atlas Bind Group"),
            layout: bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&texture_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
            ],
        });
        
        Self {
            font,
            texture,
            texture_view,
            sampler,
            bind_group,
            atlas_size,
            glyphs: std::collections::HashMap::new(),
            next_x: 2,
            next_y: 2,
            row_height: 0,
        }
    }

    /// Retorna los datos de un glifo. Si no está en el atlas, lo rasteriza y actualiza la textura en la GPU.
    fn get_or_add_glyph(&mut self, _device: &wgpu::Device, queue: &wgpu::Queue, c: char, size_px: u32) -> Option<GlyphInfo> {
        if let Some(info) = self.glyphs.get(&(c, size_px)) {
            return Some(*info);
        }
        
        // Rasterizar el glifo mediante Fontdue
        let (metrics, bitmap) = self.font.rasterize(c, size_px as f32);
        
        let width = metrics.width as u32;
        let height = metrics.height as u32;
        
        // Gestionar espacios en blanco
        if width == 0 || height == 0 {
            let info = GlyphInfo {
                uv_min: [0.0, 0.0],
                uv_max: [0.0, 0.0],
                width: 0.0,
                height: 0.0,
                bearing_x: 0.0,
                bearing_y: 0.0,
                advance: metrics.advance_width,
            };
            self.glyphs.insert((c, size_px), info);
            return Some(info);
        }
        
        // Empaquetado en la fila actual
        if self.next_x + width + 2 > self.atlas_size {
            self.next_x = 2;
            self.next_y += self.row_height + 2;
            self.row_height = 0;
        }
        
        if self.next_y + height + 2 > self.atlas_size {
            eprintln!("Warning: Font Atlas Full! Cannot pack char '{}'", c);
            return None;
        }
        
        // Escribir el mapa de bits rasterizado en la porción correspondiente de la textura de GPU
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self.texture,
                mip_level: 0,
                origin: wgpu::Origin3d {
                    x: self.next_x,
                    y: self.next_y,
                    z: 0,
                },
                aspect: wgpu::TextureAspect::All,
            },
            &bitmap,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width),
                rows_per_image: Some(height),
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        
        // Calcular coordenadas UV normalizadas
        let size_f = self.atlas_size as f32;
        let uv_min = [self.next_x as f32 / size_f, self.next_y as f32 / size_f];
        let uv_max = [(self.next_x + width) as f32 / size_f, (self.next_y + height) as f32 / size_f];
        
        let info = GlyphInfo {
            uv_min,
            uv_max,
            width: width as f32,
            height: height as f32,
            bearing_x: metrics.bounds.xmin,
            bearing_y: metrics.bounds.ymin + metrics.bounds.height,
            advance: metrics.advance_width,
        };
        
        // Actualizar el estado de la fila
        self.next_x += width + 2;
        self.row_height = std::cmp::max(self.row_height, height);
        
        self.glyphs.insert((c, size_px), info);
        Some(info)
    }
}

/// Uniforms para el pipeline de composición del Scroll.
#[repr(C)]
#[derive(Copy, Clone, Debug, bytemuck::Pod, bytemuck::Zeroable)]
struct CompGlobals {
    v_min: f32,
    v_max: f32,
    unused1: f32,
    unused2: f32,
}

/// Estado interno del renderizador gráfico WGPU con soporte para Rectángulos, Textos y Scroll.
struct State {
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    size: winit::dpi::PhysicalSize<u32>,
    
    // Pipelines gráficos diferenciados
    rect_pipeline: wgpu::RenderPipeline,
    text_pipeline: wgpu::RenderPipeline,

    // Buffers compartidos
    vertex_buffer: wgpu::Buffer,
    #[allow(dead_code)]
    globals_buffer: wgpu::Buffer,
    #[allow(dead_code)]
    globals_bind_group: wgpu::BindGroup,

    // Buffers de instanciación
    instance_buffer: Option<wgpu::Buffer>,
    instance_count: u32,
    text_instance_buffer: Option<wgpu::Buffer>,
    text_instance_count: u32,

    // Atlas de fuentes
    font_atlas: Option<FontAtlas>,

    // Control de desplazamiento (Scroll)
    scroll_y: f32,
    target_scroll_y: f32,
    max_scroll_y: f32,
    doc_height: f32,
    display_list: DisplayList,
    last_frame_time: std::time::Instant,

    // Composición offscreen
    offscreen_texture: Option<wgpu::Texture>,
    offscreen_view: Option<wgpu::TextureView>,
    offscreen_sampler: wgpu::Sampler,
    comp_pipeline: wgpu::RenderPipeline,
    comp_globals_buffer: wgpu::Buffer,
    comp_bind_group_layout: wgpu::BindGroupLayout,
    comp_bind_group: Option<wgpu::BindGroup>,
    offscreen_globals_buffer: wgpu::Buffer,
    offscreen_globals_bind_group: wgpu::BindGroup,
}

impl State {
    /// Inicializa asíncronamente WGPU utilizando una ventana nativa, cargando fuentes y render pipelines.
    async fn new(window: Arc<Window>, display_list: &DisplayList) -> Self {
        let size = window.inner_size();

        // 1. Instancia
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::all(),
            flags: wgpu::InstanceFlags::default(),
            memory_budget_thresholds: wgpu::MemoryBudgetThresholds::default(),
            backend_options: wgpu::BackendOptions::default(),
            display: None,
        });

        // 2. Superficie
        let surface = instance.create_surface(window).unwrap();

        // 3. Adaptador
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::default(),
                compatible_surface: Some(&surface),
                force_fallback_adapter: false,
            })
            .await
            .unwrap();

        // 4. Dispositivo y Cola
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("Device"),
                required_features: wgpu::Features::empty(),
                required_limits: wgpu::Limits::default(),
                ..Default::default()
            })
            .await
            .unwrap();

        // 5. Configurar Superficie
        let surface_caps = surface.get_capabilities(&adapter);
        let surface_format = surface_caps
            .formats
            .iter()
            .copied()
            .find(|f| f.is_srgb())
            .unwrap_or(surface_caps.formats[0]);

        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format: surface_format,
            width: size.width,
            height: size.height,
            present_mode: wgpu::PresentMode::Fifo,
            alpha_mode: surface_caps.alpha_modes[0],
            view_formats: vec![],
            desired_maximum_frame_latency: 2,
        };
        surface.configure(&device, &config);

        // 6. Shader WGSL para Rectángulos (Cajas) con soporte de Matriz de Vista
        let rect_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Rect Shader"),
            source: wgpu::ShaderSource::Wgsl(std::borrow::Cow::Borrowed(
                r#"
                struct Globals {
                    view_proj: mat4x4<f32>,
                };

                @group(0) @binding(0)
                var<uniform> globals: Globals;

                struct VertexInput {
                    @location(0) position: vec2<f32>,
                };

                struct InstanceInput {
                    @location(1) rect_pos: vec2<f32>,
                    @location(2) rect_size: vec2<f32>,
                    @location(3) rect_color: vec4<f32>,
                };

                struct VertexOutput {
                    @builtin(position) clip_position: vec4<f32>,
                    @location(0) color: vec4<f32>,
                };

                @vertex
                fn vs_main(
                    vertex: VertexInput,
                    instance: InstanceInput,
                ) -> VertexOutput {
                    var out: VertexOutput;
                    let pixel_pos = vertex.position * instance.rect_size + instance.rect_pos;
                    out.clip_position = globals.view_proj * vec4<f32>(pixel_pos, 0.0, 1.0);
                    out.color = instance.rect_color;
                    return out;
                }

                @fragment
                fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
                    return in.color;
                }
                "#,
            )),
        });

        // 7. Shader WGSL para Textos (Muestrea desde el Atlas de Fuentes) con soporte de Matriz de Vista
        let text_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Text Shader"),
            source: wgpu::ShaderSource::Wgsl(std::borrow::Cow::Borrowed(
                r#"
                struct Globals {
                    view_proj: mat4x4<f32>,
                };

                @group(0) @binding(0)
                var<uniform> globals: Globals;

                @group(1) @binding(0)
                var font_texture: texture_2d<f32>;
                @group(1) @binding(1)
                var font_sampler: sampler;

                struct VertexInput {
                    @location(0) position: vec2<f32>,
                };

                struct TextInstanceInput {
                    @location(1) glyph_pos: vec2<f32>,
                    @location(2) glyph_size: vec2<f32>,
                    @location(3) uv_min: vec2<f32>,
                    @location(4) uv_max: vec2<f32>,
                    @location(5) glyph_color: vec4<f32>,
                };

                struct VertexOutput {
                    @builtin(position) clip_position: vec4<f32>,
                    @location(0) uv: vec2<f32>,
                    @location(1) color: vec4<f32>,
                };

                @vertex
                fn vs_main(
                    vertex: VertexInput,
                    instance: TextInstanceInput,
                ) -> VertexOutput {
                    var out: VertexOutput;
                    let pixel_pos = vertex.position * instance.glyph_size + instance.glyph_pos;
                    out.clip_position = globals.view_proj * vec4<f32>(pixel_pos, 0.0, 1.0);
                    out.uv = mix(instance.uv_min, instance.uv_max, vertex.position);
                    out.color = instance.glyph_color;
                    return out;
                }

                @fragment
                fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
                    let coverage = textureSample(font_texture, font_sampler, in.uv).r;
                    return vec4<f32>(in.color.rgb, in.color.a * coverage);
                }
                "#,
            )),
        });

        // 8. Configurar Uniforms (Globals) con scroll_y = 0.0 inicial y matriz de vista
        use wgpu::util::DeviceExt;
        let view_proj = create_view_proj(size.width as f32, size.height as f32, 0.0);
        let globals_val = Globals {
            view_proj,
        };
        let globals_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Globals Buffer"),
            contents: bytemuck::cast_slice(&[globals_val]),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });

        let globals_bind_group_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("Globals Bind Group Layout"),
                entries: &[wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                }],
            });

        let globals_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Globals Bind Group"),
            layout: &globals_bind_group_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: globals_buffer.as_entire_binding(),
            }],
        });

        // 9. Inicializar el Vértice Estático Quad
        let vertex_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Vertex Buffer"),
            contents: bytemuck::cast_slice(VERTICES),
            usage: wgpu::BufferUsages::VERTEX,
        });

        // 10. Bind Group Layout para el Atlas de Fuentes
        let atlas_bind_group_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("Atlas Bind Group Layout"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            multisampled: false,
                            view_dimension: wgpu::TextureViewDimension::D2,
                            sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                        count: None,
                    },
                ],
            });

        // 11. Cargar Fuente del sistema o fallback
        let font_bytes = load_system_font().unwrap_or_else(|_| {
            panic!("Error crítico: No se encontró ninguna fuente TTF en /usr/share/fonts.");
        });

        let font_atlas = FontAtlas::new(&device, &atlas_bind_group_layout, font_bytes);

        // 12. Pipeline de Rectángulos
        let rect_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("Rect Pipeline Layout"),
                bind_group_layouts: &[Some(&globals_bind_group_layout)],
                immediate_size: 0,
            });

        let rect_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("Rect Pipeline"),
            layout: Some(&rect_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &rect_shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Vertex::desc(), RectInstance::desc()],
            },
            fragment: Some(wgpu::FragmentState {
                module: &rect_shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: config.format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                strip_index_format: None,
                front_face: wgpu::FrontFace::Ccw,
                cull_mode: None,
                polygon_mode: wgpu::PolygonMode::Fill,
                unclipped_depth: false,
                conservative: false,
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState {
                count: 1,
                mask: !0,
                alpha_to_coverage_enabled: false,
            },
            multiview_mask: None,
            cache: None,
        });

        // 13. Pipeline de Textos (Muestreo y alpha-blending obligatorio)
        let text_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("Text Pipeline Layout"),
                bind_group_layouts: &[
                    Some(&globals_bind_group_layout),
                    Some(&atlas_bind_group_layout),
                ],
                immediate_size: 0,
            });

        let text_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("Text Pipeline"),
            layout: Some(&text_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &text_shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Vertex::desc(), TextInstance::desc()],
            },
            fragment: Some(wgpu::FragmentState {
                module: &text_shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: config.format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                strip_index_format: None,
                front_face: wgpu::FrontFace::Ccw,
                cull_mode: None,
                polygon_mode: wgpu::PolygonMode::Fill,
                unclipped_depth: false,
                conservative: false,
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState {
                count: 1,
                mask: !0,
                alpha_to_coverage_enabled: false,
            },
            multiview_mask: None,
            cache: None,
        });

        // 14. Shader de Composición para dibujar el offscreen render target con Scroll
        let comp_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Composition Shader"),
            source: wgpu::ShaderSource::Wgsl(std::borrow::Cow::Borrowed(
                r#"
                struct CompGlobals {
                    v_min: f32,
                    v_max: f32,
                    unused1: f32,
                    unused2: f32,
                };

                @group(0) @binding(0)
                var<uniform> comp_globals: CompGlobals;
                @group(0) @binding(1)
                var t_diffuse: texture_2d<f32>;
                @group(0) @binding(2)
                var s_diffuse: sampler;

                struct VertexOutput {
                    @builtin(position) position: vec4<f32>,
                    @location(0) uv: vec2<f32>,
                };

                @vertex
                fn vs_main(@builtin(vertex_index) in_vertex_index: u32) -> VertexOutput {
                    var pos = array<vec2<f32>, 6>(
                        vec2<f32>(-1.0, -1.0),
                        vec2<f32>(1.0, -1.0),
                        vec2<f32>(-1.0, 1.0),
                        vec2<f32>(-1.0, 1.0),
                        vec2<f32>(1.0, -1.0),
                        vec2<f32>(1.0, 1.0)
                    );

                    var uvs = array<vec2<f32>, 6>(
                        vec2<f32>(0.0, 1.0),
                        vec2<f32>(1.0, 1.0),
                        vec2<f32>(0.0, 0.0),
                        vec2<f32>(0.0, 0.0),
                        vec2<f32>(1.0, 1.0),
                        vec2<f32>(1.0, 0.0)
                    );

                    var out: VertexOutput;
                    out.position = vec4<f32>(pos[in_vertex_index], 0.0, 1.0);
                    
                    let raw_uv = uvs[in_vertex_index];
                    out.uv = vec2<f32>(raw_uv.x, comp_globals.v_min + raw_uv.y * (comp_globals.v_max - comp_globals.v_min));
                    
                    return out;
                }

                @fragment
                fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
                    return textureSample(t_diffuse, s_diffuse, in.uv);
                }
                "#,
            )),
        });

        // 15. Bind Group Layout para la composición
        let comp_bind_group_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("Comp Bind Group Layout"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::VERTEX,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Uniform,
                            has_dynamic_offset: false,
                            min_binding_size: None,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            multisampled: false,
                            view_dimension: wgpu::TextureViewDimension::D2,
                            sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 2,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                        count: None,
                    },
                ],
            });

        // 16. Crear sampler para la offscreen texture
        let offscreen_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            ..Default::default()
        });

        // 17. Crear buffer para los uniformes de composición
        let comp_globals_val = CompGlobals {
            v_min: 0.0,
            v_max: 1.0,
            unused1: 0.0,
            unused2: 0.0,
        };
        let comp_globals_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Comp Globals Buffer"),
            contents: bytemuck::cast_slice(&[comp_globals_val]),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });

        // 18. Crear buffer para los uniformes de la offscreen target (sin scroll_y inicial)
        let offscreen_view_proj = create_view_proj(size.width as f32, size.height as f32, 0.0);
        let offscreen_globals_val = Globals {
            view_proj: offscreen_view_proj,
        };
        let offscreen_globals_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Offscreen Globals Buffer"),
            contents: bytemuck::cast_slice(&[offscreen_globals_val]),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });

        let offscreen_globals_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Offscreen Globals Bind Group"),
            layout: &globals_bind_group_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: offscreen_globals_buffer.as_entire_binding(),
            }],
        });

        // 19. Pipeline de Composición
        let comp_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("Comp Pipeline Layout"),
                bind_group_layouts: &[Some(&comp_bind_group_layout)],
                immediate_size: 0,
            });

        let comp_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("Comp Render Pipeline"),
            layout: Some(&comp_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &comp_shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &comp_shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: config.format,
                    blend: Some(wgpu::BlendState::REPLACE),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                strip_index_format: None,
                front_face: wgpu::FrontFace::Ccw,
                cull_mode: None,
                polygon_mode: wgpu::PolygonMode::Fill,
                unclipped_depth: false,
                conservative: false,
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState {
                count: 1,
                mask: !0,
                alpha_to_coverage_enabled: false,
            },
            multiview_mask: None,
            cache: None,
        });

        let mut state = Self {
            surface,
            device,
            queue,
            config,
            size,
            rect_pipeline,
            text_pipeline,
            vertex_buffer,
            globals_buffer,
            globals_bind_group,
            instance_buffer: None,
            instance_count: 0,
            text_instance_buffer: None,
            text_instance_count: 0,
            font_atlas: Some(font_atlas),
            scroll_y: 0.0,
            target_scroll_y: 0.0,
            max_scroll_y: 0.0,
            doc_height: 0.0,
            display_list: DisplayList { layers: vec![] },
            last_frame_time: std::time::Instant::now(),
            
            // Composición offscreen
            offscreen_texture: None,
            offscreen_view: None,
            offscreen_sampler,
            comp_pipeline,
            comp_globals_buffer,
            comp_bind_group_layout,
            comp_bind_group: None,
            offscreen_globals_buffer,
            offscreen_globals_bind_group,
        };

        state.update_display_list(display_list);
        state
    }

    /// Controla el desplazamiento vertical (Scroll) actualizando el target de scroll.
    fn scroll(&mut self, scroll_amount: f32) {
        // scroll_amount es negativo al hacer scroll hacia abajo (rueda del ratón hacia el usuario)
        // por lo que al restarlo sumamos offset (scroll_y aumenta, desplazando el contenido hacia arriba).
        self.target_scroll_y = (self.target_scroll_y - scroll_amount).clamp(0.0, self.max_scroll_y);
    }

    fn ensure_offscreen_texture(&mut self, width: u32, height: u32) {
        let needs_recreate = if let Some(ref tex) = self.offscreen_texture {
            let size = tex.size();
            size.width != width || size.height != height
        } else {
            true
        };

        if needs_recreate {
            let width = width.max(1);
            let height = height.max(1);
            let texture = self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("Offscreen Target Texture"),
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: self.config.format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            let view = texture.create_view(&wgpu::TextureViewDescriptor::default());

            let bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("Composition Bind Group"),
                layout: &self.comp_bind_group_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: self.comp_globals_buffer.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::Sampler(&self.offscreen_sampler),
                    },
                ],
            });

            self.offscreen_texture = Some(texture);
            self.offscreen_view = Some(view);
            self.comp_bind_group = Some(bind_group);
        }
    }

    fn update_offscreen_globals_buffer(&mut self, width: f32, height: f32) {
        let view_proj = create_view_proj(width, height, 0.0);
        let globals = Globals {
            view_proj,
        };
        self.queue.write_buffer(&self.offscreen_globals_buffer, 0, bytemuck::cast_slice(&[globals]));
    }

    fn rebuild_all_document_instances(&mut self) {
        // 1. Rectángulos (cajas)
        let mut rect_instances = Vec::new();
        for layer in &self.display_list.layers {
            for cmd in &layer.commands {
                if let DisplayCommand::DrawRect { x, y, width, height, color } = cmd {
                    rect_instances.push(RectInstance {
                        position: [*x, *y],
                        size: [*width, *height],
                        color: parse_color(&color),
                    });
                }
            }
        }

        if rect_instances.is_empty() {
            self.instance_buffer = None;
            self.instance_count = 0;
        } else {
            use wgpu::util::DeviceExt;
            let buffer = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("Instance Buffer"),
                contents: bytemuck::cast_slice(&rect_instances),
                usage: wgpu::BufferUsages::VERTEX,
            });
            self.instance_buffer = Some(buffer);
            self.instance_count = rect_instances.len() as u32;
        }

        // 2. Glifos de texto
        let mut text_instances = Vec::new();
        if let Some(ref mut atlas) = self.font_atlas {
            for layer in &self.display_list.layers {
                for cmd in &layer.commands {
                    if let DisplayCommand::DrawText { x, y, text, color } = cmd {
                        let color_val = parse_color(&color);
                        let size_px = 20;
                        let mut pen_x = *x;
                        let pen_y = *y;
                        
                        for c in text.chars() {
                            if let Some(glyph) = atlas.get_or_add_glyph(&self.device, &self.queue, c, size_px) {
                                let x_pos = pen_x + glyph.bearing_x;
                                let y_pos = pen_y - glyph.bearing_y;
                                
                                if glyph.width > 0.0 && glyph.height > 0.0 {
                                    text_instances.push(TextInstance {
                                        position: [x_pos, y_pos],
                                        size: [glyph.width, glyph.height],
                                        uv_min: glyph.uv_min,
                                        uv_max: glyph.uv_max,
                                        color: color_val,
                                    });
                                }
                                pen_x += glyph.advance;
                            }
                        }
                    }
                }
            }
        }

        if text_instances.is_empty() {
            self.text_instance_buffer = None;
            self.text_instance_count = 0;
        } else {
            use wgpu::util::DeviceExt;
            let buffer = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("Text Instance Buffer"),
                contents: bytemuck::cast_slice(&text_instances),
                usage: wgpu::BufferUsages::VERTEX,
            });
            self.text_instance_buffer = Some(buffer);
            self.text_instance_count = text_instances.len() as u32;
        }
    }

    fn rasterize_to_offscreen(&mut self) {
        let Some(ref view) = self.offscreen_view else { return; };
        let mut encoder = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("Offscreen Render Encoder"),
        });

        {
            let mut render_pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("Offscreen Render Pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: 0.94,
                            g: 0.95,
                            b: 0.96,
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                    depth_slice: None,
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });

            // Pase 1: Dibujado de cajas (Rects)
            render_pass.set_pipeline(&self.rect_pipeline);
            render_pass.set_bind_group(0, &self.offscreen_globals_bind_group, &[]);
            render_pass.set_vertex_buffer(0, self.vertex_buffer.slice(..));
            
            if let Some(ref inst_buf) = self.instance_buffer {
                render_pass.set_vertex_buffer(1, inst_buf.slice(..));
                render_pass.draw(0..6, 0..self.instance_count);
            }

            // Pase 2: Dibujado de texto (Glyphs)
            if let Some(ref text_inst_buf) = self.text_instance_buffer {
                if let Some(ref atlas) = self.font_atlas {
                    render_pass.set_pipeline(&self.text_pipeline);
                    render_pass.set_bind_group(0, &self.offscreen_globals_bind_group, &[]);
                    render_pass.set_bind_group(1, &atlas.bind_group, &[]);
                    render_pass.set_vertex_buffer(0, self.vertex_buffer.slice(..));
                    render_pass.set_vertex_buffer(1, text_inst_buf.slice(..));
                    
                    render_pass.draw(0..6, 0..self.text_instance_count);
                }
            }
        }

        self.queue.submit(std::iter::once(encoder.finish()));
    }

    fn update_composition_globals(&mut self) {
        let tex_height = (self.doc_height as u32).max(self.size.height) as f32;
        let tex_height = if tex_height > 0.0 { tex_height } else { 1.0 };
        let v_min = self.scroll_y / tex_height;
        let v_max = (self.scroll_y + self.size.height as f32) / tex_height;
        let comp_globals = CompGlobals {
            v_min,
            v_max,
            unused1: 0.0,
            unused2: 0.0,
        };
        self.queue.write_buffer(&self.comp_globals_buffer, 0, bytemuck::cast_slice(&[comp_globals]));
    }

    /// Parsea la lista de comandos y almacena la DisplayList, recalculando el alto del documento
    /// y regenerando la textura offscreen y las instancias.
    fn update_display_list(&mut self, display_list: &DisplayList) {
        self.display_list = display_list.clone();

        // 1. Calcular el alto del documento
        let mut doc_height = 0.0f32;
        for layer in &self.display_list.layers {
            for cmd in &layer.commands {
                match cmd {
                    DisplayCommand::DrawRect { y, height, .. } => {
                        doc_height = doc_height.max(*y + *height);
                    }
                    DisplayCommand::DrawText { y, .. } => {
                        doc_height = doc_height.max(*y + 20.0);
                    }
                }
            }
        }

        // Actualizar el alto del documento y el scroll máximo
        self.doc_height = doc_height;
        self.max_scroll_y = (self.doc_height - self.size.height as f32).max(0.0);
        self.scroll_y = self.scroll_y.min(self.max_scroll_y);
        self.target_scroll_y = self.target_scroll_y.min(self.max_scroll_y);

        // Recrear/asegurar textura offscreen para el tamaño del documento
        let tex_height = (self.doc_height as u32).max(self.size.height);
        self.ensure_offscreen_texture(self.size.width, tex_height);

        // Actualizar la matriz offscreen
        self.update_offscreen_globals_buffer(self.size.width as f32, tex_height as f32);

        // Generar instancias para todo el documento
        self.rebuild_all_document_instances();

        // Rasterizar la escena en el offscreen target
        self.rasterize_to_offscreen();

        // Actualizar uniforms de scroll/composición
        self.update_composition_globals();
    }

    /// Reconfigura el viewport, recalculando los límites de scroll y recreando la textura offscreen.
    fn resize(&mut self, new_size: winit::dpi::PhysicalSize<u32>) {
        if new_size.width > 0 && new_size.height > 0 {
            self.size = new_size;
            self.config.width = new_size.width;
            self.config.height = new_size.height;
            self.surface.configure(&self.device, &self.config);

            // Reajustar límites de desplazamiento vertical
            self.max_scroll_y = (self.doc_height - new_size.height as f32).max(0.0);
            self.scroll_y = self.scroll_y.min(self.max_scroll_y);
            self.target_scroll_y = self.target_scroll_y.min(self.max_scroll_y);

            // Recrear/asegurar textura offscreen para el nuevo tamaño
            let tex_height = (self.doc_height as u32).max(self.size.height);
            self.ensure_offscreen_texture(self.size.width, tex_height);

            // Actualizar la matriz de proyección offscreen
            self.update_offscreen_globals_buffer(self.size.width as f32, tex_height as f32);

            // Generar instancias y rasterizar
            self.rebuild_all_document_instances();
            self.rasterize_to_offscreen();

            // Actualizar uniforms de scroll/composición
            self.update_composition_globals();
        }
    }

    /// Dibuja la escena compuesta en la pantalla usando la textura offscreen y el scroll vertical.
    fn render(&mut self) -> Result<(), &'static str> {
        let current_texture = self.surface.get_current_texture();
        let output = match current_texture {
            wgpu::CurrentSurfaceTexture::Success(surface_texture) => surface_texture,
            wgpu::CurrentSurfaceTexture::Suboptimal(surface_texture) => {
                self.surface.configure(&self.device, &self.config);
                surface_texture
            }
            wgpu::CurrentSurfaceTexture::Timeout |
            wgpu::CurrentSurfaceTexture::Occluded |
            wgpu::CurrentSurfaceTexture::Validation => {
                return Ok(());
            }
            wgpu::CurrentSurfaceTexture::Outdated => {
                return Err("Outdated");
            }
            wgpu::CurrentSurfaceTexture::Lost => {
                return Err("Lost");
            }
        };

        let view = output
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("Render Encoder"),
            });

        {
            let mut render_pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("Render Pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: 0.94,
                            g: 0.95,
                            b: 0.96,
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                    depth_slice: None,
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });

            if let Some(ref comp_bind_group) = self.comp_bind_group {
                render_pass.set_pipeline(&self.comp_pipeline);
                render_pass.set_bind_group(0, comp_bind_group, &[]);
                render_pass.draw(0..6, 0..1);
            }
        }

        self.queue.submit(std::iter::once(encoder.finish()));
        output.present();

        Ok(())
    }
}

/// Busca recursivamente y carga un archivo TTF/OTF de tipografía en sistemas Linux.
fn load_system_font() -> Result<Vec<u8>, std::io::Error> {
    let common_paths = [
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
        "/usr/share/fonts/truetype/freefont/FreeSans.ttf",
    ];

    for path in &common_paths {
        if std::path::Path::new(path).exists() {
            return std::fs::read(path);
        }
    }

    fn find_ttf(dir: &std::path::Path) -> Option<std::path::PathBuf> {
        if let Ok(entries) = std::fs::read_dir(dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    if let Some(p) = find_ttf(&path) {
                        return Some(p);
                    }
                } else if path.extension().map_or(false, |ext| ext == "ttf") {
                    return Some(path);
                }
            }
        }
        None
    }

    if let Some(font_path) = find_ttf(std::path::Path::new("/usr/share/fonts")) {
        return std::fs::read(font_path);
    }

    Err(std::io::Error::new(
        std::io::ErrorKind::NotFound,
        "No system TTF fonts found under /usr/share/fonts",
    ))
}

/// Traduce colores CSS/HTML a flotantes RGBA de GPU.
fn parse_color(color_str: &str) -> [f32; 4] {
    match color_str.to_lowercase().as_str() {
        "white" => [1.0, 1.0, 1.0, 1.0],
        "black" => [0.18, 0.20, 0.25, 1.0], // Nord dark slate
        "red" => [0.93, 0.38, 0.42, 1.0], // Nord Aurora Red
        "blue" => [0.37, 0.51, 0.67, 1.0], // Nord Frost Blue
        "green" => [0.64, 0.75, 0.55, 1.0], // Nord Aurora Green
        "gray" | "grey" => [0.3, 0.34, 0.42, 1.0],
        hex if hex.starts_with('#') => {
            let hex = &hex[1..];
            if hex.len() == 6 {
                let r = u8::from_str_radix(&hex[0..2], 16).unwrap_or(0) as f32 / 255.0;
                let g = u8::from_str_radix(&hex[2..4], 16).unwrap_or(0) as f32 / 255.0;
                let b = u8::from_str_radix(&hex[4..6], 16).unwrap_or(0) as f32 / 255.0;
                [r, g, b, 1.0]
            } else if hex.len() == 3 {
                let r = u8::from_str_radix(&hex[0..1], 16).unwrap_or(0) as f32 / 15.0;
                let g = u8::from_str_radix(&hex[1..2], 16).unwrap_or(0) as f32 / 15.0;
                let b = u8::from_str_radix(&hex[2..3], 16).unwrap_or(0) as f32 / 15.0;
                [r, g, b, 1.0]
            } else {
                [0.0, 0.0, 0.0, 1.0]
            }
        }
        _ => [0.18, 0.20, 0.25, 1.0],
    }
}

/// Implementación del ApplicationHandler para winit v0.30+.
struct App {
    display_list: Option<DisplayList>,
    window: Option<Arc<Window>>,
    state: Option<State>,
    _dom_tree: Option<html_parser::DOMTree>,
    rules: Vec<browser_core::Rule>,
    js_engine: Option<browser_js::JsEngine>,
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_none() {
            let window_attributes = Window::default_attributes()
                .with_title("Zenith Browser Renderer (GPU Scroll + Clipping)")
                .with_inner_size(winit::dpi::LogicalSize::new(800.0, 600.0));
            
            let window = Arc::new(event_loop.create_window(window_attributes).unwrap());
            
            let display_list = self.display_list.take().unwrap_or_else(|| DisplayList { layers: vec![] });
            let state = pollster::block_on(State::new(Arc::clone(&window), &display_list));

            self.window = Some(window);
            self.state = Some(state);
        }
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        window_id: WindowId,
        event: WindowEvent,
    ) {
        let window = match &self.window {
            Some(w) => w,
            None => return,
        };

        if window.id() != window_id {
            return;
        }

        match event {
            WindowEvent::CloseRequested => {
                event_loop.exit();
            }
            WindowEvent::Resized(physical_size) => {
                if let Some(state) = &mut self.state {
                    state.resize(physical_size);
                }
                window.request_redraw();
            }
            WindowEvent::MouseWheel { delta, .. } => {
                // Controlar el scroll en base al delta de la rueda (rueda hacia arriba = scroll hacia arriba, etc.)
                let scroll_speed = 40.0;
                let scroll_amount = match delta {
                    winit::event::MouseScrollDelta::LineDelta(_x, y) => y * scroll_speed,
                    winit::event::MouseScrollDelta::PixelDelta(pos) => pos.y as f32,
                };
                if let Some(state) = &mut self.state {
                    state.scroll(scroll_amount);
                    state.last_frame_time = std::time::Instant::now();
                }
                window.request_redraw();
            }
            WindowEvent::RedrawRequested => {
                if let Some(state) = &mut self.state {
                    // 0. Comprobar si el DOMTree fue marcado como sucio (ej. por scripts JS)
                    if let Some(ref js_engine) = self.js_engine {
                        if js_engine.is_dirty() {
                            println!("\n[Motor de Renderizado] El DOMTree está SUCIO debido a modificaciones de JS. Recalculando layout...");
                            
                            // Re-construir el StyleTree
                            let style_tree = browser_core::StyleTree::build(
                                js_engine.dom_tree.root.clone(),
                                &self.rules,
                            );
                            
                            // Re-calcular el LayoutTree
                            let layout_tree = browser_core::LayoutTree::build(
                                style_tree.root,
                                state.size.width as f32,
                                state.size.height as f32,
                            );
                            
                            // Generar la nueva DisplayList
                            let new_display_list = browser_core::DisplayList::build(&layout_tree.root);
                            
                            // Actualizar la lista de dibujo y regenerar las instancias para la GPU con clipping
                            state.update_display_list(&new_display_list);
                            
                            // Restablecer el flag de sucio
                            js_engine.reset_dirty();
                            println!("[Motor de Renderizado] Recálculo completado exitosamente.");
                        }
                    }

                    // 1. Interpolación suave de scroll
                    let target = state.target_scroll_y;
                    let current = state.scroll_y;
                    if (current - target).abs() > 0.01 {
                        let now = std::time::Instant::now();
                        let dt = (now - state.last_frame_time).as_secs_f32().min(0.1);
                        state.last_frame_time = now;

                        // Interpolación exponencial (lerp suave)
                        let lerp_factor = 1.0 - (-12.0 * dt).exp();
                        state.scroll_y += (target - current) * lerp_factor;

                        // Si ya está muy cerca, ajustar al target exacto para no oscilar indefinidamente
                        if (state.scroll_y - target).abs() < 0.05 {
                            state.scroll_y = target;
                        }

                        // Actualizar uniforms de scroll/composición
                        state.update_composition_globals();

                        // Solicitar una nueva renderización para continuar la animación
                        window.request_redraw();
                    } else {
                        if state.scroll_y != target {
                            state.scroll_y = target;
                            state.update_composition_globals();
                        }
                        state.last_frame_time = std::time::Instant::now();
                    }

                    // 2. Renderizar el frame actual
                    match state.render() {
                        Ok(_) => {}
                        Err("Lost") | Err("Outdated") => {
                            let size = state.size;
                            state.resize(size);
                        }
                        Err(_) => {
                            event_loop.exit();
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

/// Inicia la ventana nativa cargando y dibujando la DisplayList por GPU Instancing.
pub fn run_window(display_list: DisplayList) {
    let event_loop = EventLoop::new().unwrap();
    event_loop.set_control_flow(ControlFlow::Poll);

    let mut app = App {
        display_list: Some(display_list),
        window: None,
        state: None,
        _dom_tree: None,
        rules: vec![],
        js_engine: None,
    };
    event_loop.run_app(&mut app).unwrap();
}

/// Inicia la ventana nativa ejecutando el ciclo de vida del navegador con JS y estilos dinámicos.
pub fn run_browser(
    dom_tree: html_parser::DOMTree,
    rules: Vec<browser_core::Rule>,
    js_engine: browser_js::JsEngine,
) {
    let event_loop = EventLoop::new().unwrap();
    event_loop.set_control_flow(ControlFlow::Poll);

    // Calcular el layout inicial para generar la DisplayList inicial
    let style_tree = browser_core::StyleTree::build(dom_tree.root.clone(), &rules);
    let layout_tree = browser_core::LayoutTree::build(style_tree.root, 800.0, 600.0);
    let display_list = browser_core::DisplayList::build(&layout_tree.root);

    let mut app = App {
        display_list: Some(display_list),
        window: None,
        state: None,
        _dom_tree: Some(dom_tree),
        rules,
        js_engine: Some(js_engine),
    };
    event_loop.run_app(&mut app).unwrap();
}

// =========================================================================
// ASYNC MULTITHREADED MESSAGING ARCHITECTURE
// =========================================================================

#[derive(Clone, Debug)]
pub enum MainThreadMsg {
    DisplayListUpdated(DisplayList),
    ConsoleLog(String),
    ScriptResult {
        script: String,
        result: Result<browser_js::JsEvaluationResult, String>,
    },
}

#[derive(Clone, Debug)]
pub enum LogicThreadMsg {
    MouseClick { x: f32, y: f32 },
    FetchCompleted { id: usize, success: bool, data: String },
    ScriptTask(String),
}

struct AppAsync {
    display_list: Option<DisplayList>,
    window: Option<Arc<Window>>,
    state: Option<State>,
    to_main_rx: crossbeam_channel::Receiver<MainThreadMsg>,
    to_js_tx: crossbeam_channel::Sender<LogicThreadMsg>,
    cursor_position: Option<winit::dpi::PhysicalPosition<f64>>,
}

impl ApplicationHandler<()> for AppAsync {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_none() {
            let window_attributes = Window::default_attributes()
                .with_title("Zenith Browser (Async Composition)")
                .with_inner_size(winit::dpi::LogicalSize::new(800.0, 600.0));
            
            let window = Arc::new(event_loop.create_window(window_attributes).unwrap());
            
            let display_list = self.display_list.clone().unwrap_or_else(|| DisplayList { layers: vec![] });
            let state = pollster::block_on(State::new(Arc::clone(&window), &display_list));

            self.window = Some(window);
            self.state = Some(state);
        }
    }

    fn user_event(&mut self, _event_loop: &ActiveEventLoop, _event: ()) {
        let mut updated = false;
        while let Ok(msg) = self.to_main_rx.try_recv() {
            match msg {
                MainThreadMsg::DisplayListUpdated(new_dl) => {
                    let cmd_count: usize = new_dl.layers.iter().map(|l| l.commands.len()).sum();
                    println!("[Compositor] Recibida actualización asíncrona de DisplayList ({} comandos en {} capas).", cmd_count, new_dl.layers.len());
                    if let Some(state) = &mut self.state {
                        state.update_display_list(&new_dl);
                    } else {
                        self.display_list = Some(new_dl);
                    }
                    updated = true;
                }
                MainThreadMsg::ConsoleLog(log) => {
                    println!("[JS Console] {}", log);
                }
                MainThreadMsg::ScriptResult { script, result } => {
                    match result {
                        Ok(res) => {
                            println!("[Main Thread] Script completado con éxito!");
                            println!("  Script: {}", script);
                            println!("  Resultado: {}", res.result);
                            println!("  Logs: {:?}", res.logs);
                            if let Some(err) = res.error {
                                println!("  Error: {}", err);
                            }
                        }
                        Err(panic_msg) => {
                            eprintln!("[Main Thread ERROR] El hilo de JS PANICKEÓ al evaluar el script!");
                            eprintln!("  Script: {}", script);
                            eprintln!("  Mensaje de Pánico: {}", panic_msg);
                        }
                    }
                }
            }
        }
        if updated {
            if let Some(window) = &self.window {
                window.request_redraw();
            }
        }
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        window_id: WindowId,
        event: WindowEvent,
    ) {
        let window = match &self.window {
            Some(w) => w,
            None => return,
        };

        if window.id() != window_id {
            return;
        }

        match event {
            WindowEvent::CloseRequested => {
                event_loop.exit();
            }
            WindowEvent::Resized(physical_size) => {
                if let Some(state) = &mut self.state {
                    state.resize(physical_size);
                }
                window.request_redraw();
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.cursor_position = Some(position);
            }
            WindowEvent::MouseInput { state: winit::event::ElementState::Pressed, button: winit::event::MouseButton::Left, .. } => {
                if let Some(pos) = self.cursor_position {
                    println!("[Compositor] Click detectado en ventana gráfica en ({}, {}). Enviando a Logic Thread...", pos.x, pos.y);
                    self.to_js_tx.send(LogicThreadMsg::MouseClick { x: pos.x as f32, y: pos.y as f32 }).ok();
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let scroll_speed = 40.0;
                let scroll_amount = match delta {
                    winit::event::MouseScrollDelta::LineDelta(_x, y) => y * scroll_speed,
                    winit::event::MouseScrollDelta::PixelDelta(pos) => pos.y as f32,
                };
                if let Some(state) = &mut self.state {
                    state.scroll(scroll_amount);
                    state.last_frame_time = std::time::Instant::now();
                }
                window.request_redraw();
            }
            WindowEvent::RedrawRequested => {
                if let Some(state) = &mut self.state {
                    // Smooth scroll interpolation
                    let target = state.target_scroll_y;
                    let current = state.scroll_y;
                    if (current - target).abs() > 0.01 {
                        let now = std::time::Instant::now();
                        let dt = (now - state.last_frame_time).as_secs_f32().min(0.1);
                        state.last_frame_time = now;

                        let lerp_factor = 1.0 - (-12.0 * dt).exp();
                        state.scroll_y += (target - current) * lerp_factor;

                        if (state.scroll_y - target).abs() < 0.05 {
                            state.scroll_y = target;
                        }

                        state.update_composition_globals();
                        window.request_redraw();
                    } else {
                        if state.scroll_y != target {
                            state.scroll_y = target;
                            state.update_composition_globals();
                        }
                        state.last_frame_time = std::time::Instant::now();
                    }

                    match state.render() {
                        Ok(_) => {}
                        Err("Lost") | Err("Outdated") => {
                            let size = state.size;
                            state.resize(size);
                        }
                        Err(_) => {
                            event_loop.exit();
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

/// Inicia la ventana nativa y la lógica del navegador de forma asíncrona y multihilo.
pub fn run_browser_async(
    url_opt: Option<String>,
    default_rules: Vec<browser_core::Rule>,
) {
    let (to_js_tx, to_js_rx) = crossbeam_channel::unbounded::<LogicThreadMsg>();
    run_browser_async_with_channels(url_opt, default_rules, to_js_tx, to_js_rx);
}

/// Inicia la ventana nativa y la lógica del navegador recibiendo canales preestablecidos.
pub fn run_browser_async_with_channels(
    url_opt: Option<String>,
    default_rules: Vec<browser_core::Rule>,
    to_js_tx: crossbeam_channel::Sender<LogicThreadMsg>,
    to_js_rx: crossbeam_channel::Receiver<LogicThreadMsg>,
) {
    let event_loop = EventLoop::<()>::with_user_event().build().unwrap();
    event_loop.set_control_flow(ControlFlow::Poll);
    let proxy = event_loop.create_proxy();

    let (to_main_tx, to_main_rx) = crossbeam_channel::unbounded::<MainThreadMsg>();

    let rules_clone = default_rules.clone();
    let proxy_clone = proxy.clone();
    let to_main_tx_clone = to_main_tx.clone();
    let to_js_tx_for_logic = to_js_tx.clone();

    // Spawning the Logic Thread (handles Network, Parsing, JS engine and Layout calculations)
    std::thread::spawn(move || {
        // 1) Descarga de HTML vía Red / Carga de página local
        let html = if let Some(ref url) = url_opt {
            if url.starts_with("http://") || url.starts_with("https://") {
                println!("\n[Logic Thread] Descargando HTML desde red: {}", url);
                match pollster::block_on(browser_core::fetch_secure_html(url)) {
                    Ok(body) => {
                        println!("[Logic Thread] Descarga completada con éxito ({} bytes).", body.len());
                        body
                    }
                    Err(e) => {
                        eprintln!("[Logic Thread ERROR] Error al descargar: {}. Usando página local por defecto.", e);
                        get_default_html_async()
                    }
                }
            } else {
                println!("\n[Logic Thread] Leyendo HTML local desde ruta: {}", url);
                match std::fs::read_to_string(url) {
                    Ok(content) => {
                        println!("[Logic Thread] Lectura de archivo local completada ({} bytes).", content.len());
                        content
                    }
                    Err(e) => {
                        eprintln!("[Logic Thread ERROR] Error al leer archivo local: {}. Usando página local por defecto.", e);
                        get_default_html_async()
                    }
                }
            }
        } else {
            println!("\n[Logic Thread] No se especificó URL o archivo. Usando página local por defecto.");
            get_default_html_async()
        };

        // 2) Parseo a DOM
        println!("[Logic Thread] Parseando HTML y construyendo el DOMTree...");
        let dom_tree = html_parser::DOMTree::parse(&html);

        // 3) Inicialización del motor JS y evaluación de scripts JS incrustados
        println!("[Logic Thread] Inicializando motor JavaScript (QuickJS)...");
        let to_js_tx_clone = to_js_tx_for_logic.clone();
        let js_engine = browser_js::JsEngine::new_with_fetch(dom_tree.clone(), move |id, url| {
            println!("[Logic Thread] Iniciando fetch asíncrono desde JS para URL: {}", url);
            let to_js_tx_inner = to_js_tx_clone.clone();
            std::thread::spawn(move || {
                let rt = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .unwrap();
                match rt.block_on(browser_core::fetch_secure_html(&url)) {
                    Ok(body) => {
                        println!("[Fetch Thread] Fetch completado con éxito ({} bytes).", body.len());
                        to_js_tx_inner.send(LogicThreadMsg::FetchCompleted { id, success: true, data: body }).ok();
                    }
                    Err(e) => {
                        eprintln!("[Fetch Thread ERROR] Fetch fallido: {}", e);
                        to_js_tx_inner.send(LogicThreadMsg::FetchCompleted { id, success: false, data: e.to_string() }).ok();
                    }
                }
            });
        })
        .expect("Error al inicializar el motor de JavaScript");

        println!("[Logic Thread] Buscando y ejecutando scripts incrustados...");
        execute_scripts_async(&dom_tree.root, &js_engine);

        // 4) Extracción y Resolución de Estilos CSS
        println!("[Logic Thread] Extrayendo reglas CSS del documento y resolviendo Estilos...");
        let mut rules = rules_clone;
        extract_css_rules_async(&dom_tree.root, &mut rules);

        // 5) Cálculo de Layout inicial
        println!("[Logic Thread] Ejecutando cálculo de Layout inicial...");
        let style_tree = browser_core::StyleTree::build(dom_tree.root.clone(), &rules);
        let mut layout_tree = browser_core::LayoutTree::build(style_tree.root, 800.0, 600.0);

        // 6) Generación de DisplayList inicial
        println!("[Logic Thread] Generando DisplayList inicial...");
        let display_list = browser_core::DisplayList::build(&layout_tree.root);

        // Enviar la DisplayList inicial al hilo principal de renderizado
        to_main_tx_clone.send(MainThreadMsg::DisplayListUpdated(display_list)).unwrap();
        proxy_clone.send_event(()).ok();

        // 7) Bucle principal de eventos de la lógica
        while let Ok(msg) = to_js_rx.recv() {
            match msg {
                LogicThreadMsg::MouseClick { x, y } => {
                    println!("[Logic Thread] Click en ({}, {}) recibido. Ejecutando hit-testing y disparando evento...", x, y);
                    if let Some(hit_node) = browser_core::hit_test(&layout_tree, x as f64, y as f64) {
                        let node_ptr = std::rc::Rc::as_ptr(&hit_node) as usize;
                        if let Err(e) = js_engine.trigger_click(node_ptr, x, y) {
                            eprintln!("[Logic Thread ERROR] Falló al disparar click en JS: {}", e);
                        }
                    } else {
                        println!("[Logic Thread] El clic en ({}, {}) no interceptó ningún elemento.", x, y);
                    }
                }
                LogicThreadMsg::FetchCompleted { id, success, data } => {
                    println!("[Logic Thread] Procesando finalización de fetch ID: {}", id);
                    js_engine.resolve_fetch(id, success, &data);
                }
                LogicThreadMsg::ScriptTask(script) => {
                    println!("[Logic Thread] Procesando ScriptTask: {}", script);
                    let result = js_engine.evaluate(&script);
                    let res_to_send = if let Some(ref err) = result.error {
                        if err.starts_with("JS thread panicked:") {
                            Err(err.clone())
                        } else {
                            Ok(result.clone())
                        }
                    } else {
                        Ok(result.clone())
                    };

                    to_main_tx_clone.send(MainThreadMsg::ScriptResult {
                        script,
                        result: res_to_send,
                    }).unwrap();
                    proxy_clone.send_event(()).ok();
                }
            }

            // Si el JS modificó el DOM, recalculamos el layout de forma asíncrona y emitimos DisplayList
            if js_engine.is_dirty() {
                println!("[Logic Thread] DOMTree modificado. Recalculando layout de forma asíncrona...");
                let style_tree = browser_core::StyleTree::build(dom_tree.root.clone(), &rules);
                layout_tree = browser_core::LayoutTree::build(style_tree.root, 800.0, 600.0);
                let new_display_list = browser_core::DisplayList::build(&layout_tree.root);

                to_main_tx_clone.send(MainThreadMsg::DisplayListUpdated(new_display_list)).unwrap();
                proxy_clone.send_event(()).ok();

                js_engine.reset_dirty();
            }
        }
    });

    let mut app = AppAsync {
        display_list: None,
        window: None,
        state: None,
        to_main_rx,
        to_js_tx,
        cursor_position: None,
    };
    event_loop.run_app(&mut app).unwrap();
}

fn get_default_html_async() -> String {
    r##"
    <html>
        <head>
            <style>
                body {
                    background-color: #2e3440; /* Nord Dark Slate */
                    width: 750px;
                }
                #header {
                    background-color: #5e81ac; /* Nord Frost Blue */
                    height: 120px;
                }
                .content-box {
                    background-color: #d8dee9; /* Nord Light Gray */
                    height: 180px;
                }
                .highlight {
                    background-color: #bf616a; /* Nord Aurora Red */
                }
                .green {
                    background-color: #a3be8c; /* Nord Aurora Green */
                }
                #footer {
                    background-color: #4c566a; /* Nord Intermediate Gray */
                    height: 100px;
                }
            </style>
        </head>
        <body>
            <div id="header">
                Zenith Integrated Web Browser (Async)
            </div>
            <div id="main-content" class="content-box">
                Original text defined inside DOM (Click anywhere to trigger JS)
            </div>
            <div id="dynamic-box" class="content-box green">
                Green Nord Box (will change dynamically)
            </div>
            <div id="footer">
                Dynamic WGPU + QuickJS Browser Engine
            </div>

            <script>
                console.log("[JS] Ejecutando script de demostración...");
                
                // Modificar el texto del contenedor principal
                let content = document.getElementById("main-content");
                if (content) {
                    console.log("[JS] Elemento #main-content encontrado. Modificando textContent...");
                    content.textContent = "This content has been dynamically injected by JavaScript during script evaluation!";
                }

                // Modificar color de fondo del contenedor dinámico
                let dynamicBox = document.getElementById("dynamic-box");
                if (dynamicBox) {
                    console.log("[JS] Elemento #dynamic-box encontrado. Modificando backgroundColor de verde a rojo Nord...");
                    dynamicBox.style.backgroundColor = "#bf616a"; // Cambia el color a Nord Red
                    dynamicBox.textContent = "Nord Red Box (Updated from JS!)";
                }

                // Global click handler
                function onclick(x, y) {
                    console.log("[JS] Click detectado en la posición: " + x + ", " + y);
                    let footer = document.getElementById("footer");
                    if (footer) {
                        footer.textContent = "Last click: (" + Math.round(x) + ", " + Math.round(y) + ")";
                        footer.style.backgroundColor = "#a3be8c"; // Cambia a verde Nord
                    }
                    let contentBox = document.getElementById("main-content");
                    if (contentBox) {
                        contentBox.textContent = "Click processed asynchronously by JS thread! Position: (" + Math.round(x) + ", " + Math.round(y) + ")";
                        contentBox.style.backgroundColor = "#88c0d0"; // Cambia a azul Nord claro
                    }
                }
            </script>
        </body>
    </html>
    "##.to_string()
}

fn execute_scripts_async(node: &Rc<RefCell<html_parser::Node>>, engine: &browser_js::JsEngine) {
    let borrow = node.borrow();
    if let html_parser::NodeData::Element { name, .. } = &borrow.data {
        if name == "script" {
            let mut script_code = String::new();
            for child in &borrow.children {
                if let html_parser::NodeData::Text { text } = &child.borrow().data {
                    script_code.push_str(text);
                }
            }
            if !script_code.is_empty() {
                println!("\n--- [JS ENGINE] EJECUTANDO SCRIPT INCRUSTADO ---");
                let result = engine.evaluate(&script_code);
                if let Some(err) = result.error {
                    eprintln!("[JS ERROR] Falló la ejecución del script: {}", err);
                } else {
                    println!("[JS SUCCESS] Script completado con resultado: {}", result.result);
                }
                println!("-----------------------------------------------\n");
            }
        }
    }
    for child in &borrow.children {
        execute_scripts_async(child, engine);
    }
}

fn extract_css_rules_async(node: &Rc<RefCell<html_parser::Node>>, rules: &mut Vec<browser_core::Rule>) {
    let borrow = node.borrow();
    if let html_parser::NodeData::Element { name, .. } = &borrow.data {
        if name == "style" {
            let mut css_code = String::new();
            for child in &borrow.children {
                if let html_parser::NodeData::Text { text } = &child.borrow().data {
                    css_code.push_str(text);
                }
            }
            if !css_code.is_empty() {
                println!("[CSS Parser] Extrayendo reglas CSS de la etiqueta <style>...");
                let parsed_rules = browser_core::parse_css(&css_code);
                println!("[CSS Parser] Se encontraron y parsearon {} reglas.", parsed_rules.len());
                rules.extend(parsed_rules);
            }
        }
    }
    for child in &borrow.children {
        extract_css_rules_async(child, rules);
    }
}
