// MapLibre custom layer that draws a radar volume in 3D by ray marching.
//
// The Rust core resamples a Level II volume onto a box of voxels (byte codes,
// x east, y north, z up from sea level). The box goes to the GPU as a 3D
// texture. Each pixel casts a ray from the camera through the box and
// composites what it passes, front to back:
//   cloud:  every voxel glows in its palette color, more opaque the stronger
//           it is, so cores show through the lighter rain around them;
//   shells: lit surfaces at three reflectivity levels, nested and
//           translucent, like isosurfaces in desktop radar software.
// Heights are true (meters) times a vertical exaggeration.

import { TEX_WIDTH } from './palettes.js';

const VS = `#version 300 es
in vec3 a_pos;          // unit cube corner
uniform mat4 u_matrix;  // unit cube -> clip
out vec3 v_pos;
void main() {
  v_pos = a_pos;
  gl_Position = u_matrix * vec4(a_pos, 1.0);
}`;

const FS = `#version 300 es
precision highp float;
precision highp sampler3D;
in vec3 v_pos;
uniform sampler3D u_vol;
uniform sampler2D u_pal;     // premultiplied RGBA over u_domain
uniform vec2 u_domain;
uniform vec2 u_range;        // value of code 1 and code 255
uniform vec3 u_eye;          // camera in unit-cube coordinates
uniform vec3 u_dims;         // voxels
uniform vec3 u_light;        // toward the light, unit-cube space (normalised)
uniform float u_thr;         // weakest value shown
uniform vec3 u_shells;       // shell levels (shells mode)
uniform int u_mode;          // 0 cloud, 1 shells
uniform float u_density;
uniform float u_opacity;
out vec4 frag;

float valueAt(vec3 p) {
  float c = texture(u_vol, p).r * 255.0;
  return u_range.x + (c - 1.0) * (u_range.y - u_range.x) / 254.0;
}

vec4 palette(float v) {
  float x = (v - u_domain.x) / (u_domain.y - u_domain.x);
  return texture(u_pal, vec2(clamp(x, 0.0, 1.0), 0.5));
}

vec3 normalAt(vec3 p) {
  vec3 e = 1.0 / u_dims;
  vec3 g = vec3(
    valueAt(p + vec3(e.x, 0, 0)) - valueAt(p - vec3(e.x, 0, 0)),
    valueAt(p + vec3(0, e.y, 0)) - valueAt(p - vec3(0, e.y, 0)),
    valueAt(p + vec3(0, 0, e.z)) - valueAt(p - vec3(0, 0, e.z)));
  // Gradient in voxel units, pointing out of the echo.
  g *= u_dims;
  float l = length(g);
  return l > 1e-4 ? -g / l : vec3(0.0, 0.0, 1.0);
}

void main() {
  vec3 dir = normalize(v_pos - u_eye);
  // Slab intersection with the unit cube.
  vec3 inv = 1.0 / dir;
  vec3 t0 = (vec3(0.0) - u_eye) * inv, t1 = (vec3(1.0) - u_eye) * inv;
  vec3 tn = min(t0, t1), tf = max(t0, t1);
  float tEnter = max(max(max(tn.x, tn.y), tn.z), 0.0);
  float tExit = min(min(tf.x, tf.y), tf.z);
  if (tExit <= tEnter) discard;
  // Every face is drawn; only the one where the ray leaves the box marches.
  if (length(v_pos - u_eye) < tExit * 0.999 - 1e-5) discard;
  vec3 a = u_eye + dir * tEnter, b = u_eye + dir * tExit;
  float lenVox = length((b - a) * u_dims);
  int steps = int(clamp(ceil(lenVox / 0.7), 1.0, 480.0));
  vec3 stepV = (b - a) / float(steps);
  float stepVox = lenVox / float(steps);
  // Jitter the start to hide banding.
  float jitter = fract(sin(dot(gl_FragCoord.xy, vec2(12.9898, 78.233))) * 43758.5453);
  vec3 p = a + stepV * jitter;
  vec4 acc = vec4(0.0);
  float prev = valueAt(p);
  for (int i = 0; i < 480; i++) {
    if (i >= steps || acc.a > 0.97) break;
    float v = valueAt(p);
    if (u_mode == 0) {
      if (v >= u_thr) {
        float s = clamp((v - u_thr) / 45.0, 0.0, 1.0);
        float alpha = 1.0 - pow(1.0 - clamp(u_density * (0.04 + 0.5 * s * s), 0.0, 1.0), stepVox);
        vec4 c = palette(v);
        if (c.a > 0.0) {
          vec3 rgb = c.rgb / c.a;
          if (alpha > 0.02) {
            vec3 n = normalAt(p);
            rgb *= 0.55 + 0.45 * max(dot(n, u_light), 0.0);
          }
          acc.rgb += (1.0 - acc.a) * rgb * alpha;
          acc.a += (1.0 - acc.a) * alpha;
        }
      }
    } else {
      for (int k = 0; k < 3; k++) {
        float L = u_shells[k];
        if (L <= 0.0) continue;
        // Entering echo of at least L (from either side of the surface).
        if ((prev < L) != (v < L)) {
          float f = clamp((L - prev) / (v - prev), 0.0, 1.0);
          vec3 q = p - stepV * (1.0 - f);
          vec3 n = normalAt(q);
          if (dot(n, dir) > 0.0) n = -n;
          vec4 c = palette(L);
          vec3 rgb = c.a > 0.0 ? c.rgb / c.a : vec3(1.0);
          float diff = max(dot(n, u_light), 0.0);
          vec3 h = normalize(u_light - dir);
          float spec = pow(max(dot(n, h), 0.0), 24.0) * 0.35;
          rgb = rgb * (0.4 + 0.6 * diff) + spec;
          float alpha = k == 0 ? 0.28 : k == 1 ? 0.55 : 0.9;
          acc.rgb += (1.0 - acc.a) * rgb * alpha;
          acc.a += (1.0 - acc.a) * alpha;
        }
      }
    }
    prev = v;
    p += stepV;
  }
  if (acc.a < 0.003) discard;
  frag = acc * u_opacity;
}`;

const OUTLINE_FS = `#version 300 es
precision highp float;
uniform vec4 u_color;
out vec4 frag;
void main() { frag = u_color; }`;

function compile(gl, type, src) {
  const s = gl.createShader(type);
  gl.shaderSource(s, src);
  gl.compileShader(s);
  if (!gl.getShaderParameter(s, gl.COMPILE_STATUS)) throw new Error(gl.getShaderInfoLog(s));
  return s;
}

function program(gl, vs, fs, names) {
  const p = gl.createProgram();
  gl.attachShader(p, compile(gl, gl.VERTEX_SHADER, vs));
  gl.attachShader(p, compile(gl, gl.FRAGMENT_SHADER, fs));
  gl.linkProgram(p);
  if (!gl.getProgramParameter(p, gl.LINK_STATUS)) throw new Error(gl.getProgramInfoLog(p));
  const u = {};
  for (const n of names) u[n] = gl.getUniformLocation(p, n);
  return { p, u, a: gl.getAttribLocation(p, 'a_pos') };
}

// Column-major 4x4 helpers in float64.
function mul(a, b) {
  const o = new Float64Array(16);
  for (let c = 0; c < 4; c++) {
    for (let r = 0; r < 4; r++) {
      o[c * 4 + r] = a[r] * b[c * 4] + a[4 + r] * b[c * 4 + 1] + a[8 + r] * b[c * 4 + 2] + a[12 + r] * b[c * 4 + 3];
    }
  }
  return o;
}

function invert(m) {
  const [a00, a01, a02, a03, a10, a11, a12, a13, a20, a21, a22, a23, a30, a31, a32, a33] = m;
  const b00 = a00 * a11 - a01 * a10, b01 = a00 * a12 - a02 * a10, b02 = a00 * a13 - a03 * a10;
  const b03 = a01 * a12 - a02 * a11, b04 = a01 * a13 - a03 * a11, b05 = a02 * a13 - a03 * a12;
  const b06 = a20 * a31 - a21 * a30, b07 = a20 * a32 - a22 * a30, b08 = a20 * a33 - a23 * a30;
  const b09 = a21 * a32 - a22 * a31, b10 = a21 * a33 - a23 * a31, b11 = a22 * a33 - a23 * a32;
  const det = b00 * b11 - b01 * b10 + b02 * b09 + b03 * b08 - b04 * b07 + b05 * b06;
  if (!det) return null;
  const d = 1 / det;
  return new Float64Array([
    (a11 * b11 - a12 * b10 + a13 * b09) * d, (a02 * b10 - a01 * b11 - a03 * b09) * d, (a31 * b05 - a32 * b04 + a33 * b03) * d, (a22 * b04 - a21 * b05 - a23 * b03) * d,
    (a12 * b08 - a10 * b11 - a13 * b07) * d, (a00 * b11 - a02 * b08 + a03 * b07) * d, (a32 * b02 - a30 * b05 - a33 * b01) * d, (a20 * b05 - a22 * b02 + a23 * b01) * d,
    (a10 * b10 - a11 * b08 + a13 * b06) * d, (a01 * b08 - a00 * b10 - a03 * b06) * d, (a30 * b04 - a31 * b02 + a33 * b00) * d, (a21 * b02 - a20 * b04 - a23 * b00) * d,
    (a11 * b07 - a10 * b09 - a12 * b06) * d, (a00 * b09 - a01 * b07 + a02 * b06) * d, (a31 * b01 - a30 * b03 - a32 * b00) * d, (a20 * b03 - a21 * b01 + a22 * b00) * d,
  ]);
}

const mercX = (lon) => (lon + 180) / 360;
const mercY = (lat) => {
  const s = Math.sin((Math.max(-85.0511, Math.min(85.0511, lat)) * Math.PI) / 180);
  return 0.5 - Math.log((1 + s) / (1 - s)) / (4 * Math.PI);
};

export class VolumeLayer {
  constructor(id) {
    this.id = id;
    this.type = 'custom';
    this.renderingMode = '3d';
    this.vol = null;
    this.opts = { mode: 'cloud', thr: 20, shells: [20, 40, 55], exag: 3, density: 1, opacity: 1, domain: [0, 1] };
    this.palette = null;
  }

  onAdd(map, gl) {
    this.map = map;
    this.gl = gl;
    if (!(gl instanceof WebGL2RenderingContext)) { this.failed = 'WebGL 2 is not available in this browser.'; return; }
    this.prog = program(gl, VS, FS, ['u_matrix', 'u_vol', 'u_pal', 'u_domain', 'u_range', 'u_eye', 'u_dims', 'u_light', 'u_thr', 'u_shells', 'u_mode', 'u_density', 'u_opacity']);
    this.line = program(gl, VS, OUTLINE_FS, ['u_matrix', 'u_color']);
    // Unit cube: 8 corners, 12 triangles, and 12 edges for the outline.
    const v = new Float32Array([0, 0, 0, 1, 0, 0, 1, 1, 0, 0, 1, 0, 0, 0, 1, 1, 0, 1, 1, 1, 1, 0, 1, 1]);
    const tri = new Uint16Array([0, 2, 1, 0, 3, 2, 4, 5, 6, 4, 6, 7, 0, 1, 5, 0, 5, 4, 1, 2, 6, 1, 6, 5, 2, 3, 7, 2, 7, 6, 3, 0, 4, 3, 4, 7]);
    const edges = new Uint16Array([0, 1, 1, 2, 2, 3, 3, 0, 0, 4, 1, 5, 2, 6, 3, 7]);
    this.vbo = gl.createBuffer();
    gl.bindBuffer(gl.ARRAY_BUFFER, this.vbo);
    gl.bufferData(gl.ARRAY_BUFFER, v, gl.STATIC_DRAW);
    const vao = (prog, idx) => {
      const a = gl.createVertexArray();
      gl.bindVertexArray(a);
      gl.bindBuffer(gl.ARRAY_BUFFER, this.vbo);
      gl.enableVertexAttribArray(prog.a);
      gl.vertexAttribPointer(prog.a, 3, gl.FLOAT, false, 12, 0);
      const ibo = gl.createBuffer();
      gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER, ibo);
      gl.bufferData(gl.ELEMENT_ARRAY_BUFFER, idx, gl.STATIC_DRAW);
      gl.bindVertexArray(null);
      return { a, ibo, n: idx.length };
    };
    this.cube = vao(this.prog, tri);
    this.edges = vao(this.line, edges);
    this.palTex = gl.createTexture();
    gl.bindTexture(gl.TEXTURE_2D, this.palTex);
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, TEX_WIDTH, 1, 0, gl.RGBA, gl.UNSIGNED_BYTE, new Uint8Array(TEX_WIDTH * 4));
    for (const [k, val] of [[gl.TEXTURE_MIN_FILTER, gl.LINEAR], [gl.TEXTURE_MAG_FILTER, gl.LINEAR], [gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE], [gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE]]) gl.texParameteri(gl.TEXTURE_2D, k, val);
    if (this.palette) this.setPalette(...this.palette);
    if (this.vol) this.upload();
  }

  onRemove() {
    const gl = this.gl;
    if (!gl || this.failed) return;
    if (this.volTex) gl.deleteTexture(this.volTex);
    gl.deleteTexture(this.palTex);
    gl.deleteBuffer(this.vbo);
    for (const o of [this.cube, this.edges]) { gl.deleteBuffer(o.ibo); gl.deleteVertexArray(o.a); }
    gl.deleteProgram(this.prog.p);
    gl.deleteProgram(this.line.p);
    this.volTex = null;
  }

  setPalette(pixels, domain) {
    this.palette = [pixels, domain];
    this.opts.domain = domain;
    if (!this.gl || this.failed) return;
    const gl = this.gl;
    gl.bindTexture(gl.TEXTURE_2D, this.palTex);
    gl.texSubImage2D(gl.TEXTURE_2D, 0, 0, 0, TEX_WIDTH, 1, gl.RGBA, gl.UNSIGNED_BYTE, pixels);
    this.map?.triggerRepaint();
  }

  setOptions(o) {
    Object.assign(this.opts, o);
    this.map?.triggerRepaint();
  }

  /** vol: { meta: { lat, lon, half_km, nxy, nz, top_km, vmin, vmax }, codes: Uint8Array } */
  setVolume(vol) {
    this.vol = vol;
    if (this.gl && !this.failed) this.upload();
    this.map?.triggerRepaint();
  }

  upload() {
    const gl = this.gl;
    const m = this.vol.meta;
    if (this.volTex) gl.deleteTexture(this.volTex);
    this.volTex = gl.createTexture();
    gl.bindTexture(gl.TEXTURE_3D, this.volTex);
    gl.pixelStorei(gl.UNPACK_ALIGNMENT, 1);
    gl.texImage3D(gl.TEXTURE_3D, 0, gl.R8, m.nxy, m.nxy, m.nz, 0, gl.RED, gl.UNSIGNED_BYTE, this.vol.codes);
    for (const [k, val] of [[gl.TEXTURE_MIN_FILTER, gl.LINEAR], [gl.TEXTURE_MAG_FILTER, gl.LINEAR], [gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE], [gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE], [gl.TEXTURE_WRAP_R, gl.CLAMP_TO_EDGE]]) gl.texParameteri(gl.TEXTURE_3D, k, val);
  }

  /** Unit cube -> world (MapLibre pixels for x, y; meters for z). */
  model() {
    const m = this.vol.meta;
    const ws = this.map.transform.worldSize;
    const dlat = m.half_km / 110.57;
    const dlon = m.half_km / (111.32 * Math.cos((m.lat * Math.PI) / 180));
    const x0 = mercX(m.lon - dlon) * ws, x1 = mercX(m.lon + dlon) * ws;
    const yS = mercY(m.lat - dlat) * ws, yN = mercY(m.lat + dlat) * ws;
    const zTop = m.top_km * 1000 * this.opts.exag;
    // x' = x0 + u (x1 - x0); y' = yS + v (yN - yS); z' = w zTop.
    return new Float64Array([x1 - x0, 0, 0, 0, 0, yN - yS, 0, 0, 0, 0, zTop, 0, x0, yS, 0, 1]);
  }

  render(gl, args) {
    if (!this.vol || this.failed || !this.prog || !this.volTex) return;
    const m = this.vol.meta;
    const mvp = mul(args.modelViewProjectionMatrix, this.model());
    const inv = invert(mvp);
    if (!inv) return;
    // Camera: the point the projection sends to w = 0.
    const e = [inv[8], inv[9], inv[10], inv[11]];
    const ew = Math.abs(e[3]) > 1e-12 ? e[3] : 1e-12;
    const eye = [e[0] / ew, e[1] / ew, e[2] / ew];
    const matrix = new Float32Array(mvp);
    const o = this.opts;

    gl.disable(gl.DEPTH_TEST);
    gl.disable(gl.STENCIL_TEST);
    gl.enable(gl.BLEND);
    gl.blendFunc(gl.ONE, gl.ONE_MINUS_SRC_ALPHA);
    gl.disable(gl.CULL_FACE);

    const P = this.prog;
    gl.useProgram(P.p);
    gl.uniformMatrix4fv(P.u.u_matrix, false, matrix);
    gl.activeTexture(gl.TEXTURE0);
    gl.bindTexture(gl.TEXTURE_3D, this.volTex);
    gl.uniform1i(P.u.u_vol, 0);
    gl.activeTexture(gl.TEXTURE1);
    gl.bindTexture(gl.TEXTURE_2D, this.palTex);
    gl.uniform1i(P.u.u_pal, 1);
    gl.uniform2f(P.u.u_domain, o.domain[0], o.domain[1]);
    gl.uniform2f(P.u.u_range, m.vmin, m.vmax);
    gl.uniform3f(P.u.u_eye, eye[0], eye[1], eye[2]);
    gl.uniform3f(P.u.u_dims, m.nxy, m.nxy, m.nz);
    // Light from the upper south-west, in box space (z squashed by the box's aspect).
    const aspect = (m.top_km * o.exag) / (2 * m.half_km);
    const l = [-0.5, -0.6, 0.8 / Math.max(aspect, 0.05)];
    const ll = Math.hypot(...l);
    gl.uniform3f(P.u.u_light, l[0] / ll, l[1] / ll, l[2] / ll);
    gl.uniform1f(P.u.u_thr, o.thr);
    gl.uniform3f(P.u.u_shells, ...o.shells);
    gl.uniform1i(P.u.u_mode, o.mode === 'shells' ? 1 : 0);
    gl.uniform1f(P.u.u_density, o.density);
    gl.uniform1f(P.u.u_opacity, o.opacity);
    gl.bindVertexArray(this.cube.a);
    gl.drawElements(gl.TRIANGLES, this.cube.n, gl.UNSIGNED_SHORT, 0);

    const L = this.line;
    gl.useProgram(L.p);
    gl.uniformMatrix4fv(L.u.u_matrix, false, matrix);
    gl.uniform4f(L.u.u_color, 0.55, 0.6, 0.7, 0.55);
    gl.bindVertexArray(this.edges.a);
    gl.drawElements(gl.LINES, this.edges.n, gl.UNSIGNED_SHORT, 0);
    gl.bindVertexArray(null);
  }
}
