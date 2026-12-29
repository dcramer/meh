import { AnimationMixer, Box3, DirectionalLight, NeutralToneMapping, type Object3D, PMREMGenerator, PerspectiveCamera, Raycaster, Scene, Sphere, Timer, Vector2, Vector3, WebGLRenderer } from "three";
import { OrbitControls } from "three/addons/controls/OrbitControls.js";
import { RoomEnvironment } from "three/addons/environments/RoomEnvironment.js";
import { type GLTF, GLTFLoader } from "three/addons/loaders/GLTFLoader.js";
import camera from "./camera.json" with { type: "json" };

const SEES_DEGREES = camera.seesDegrees;
const FROM = new Vector3(...(camera.from as [number, number, number])).normalize();
const OVER_THE_SHOULDER = new Vector3(0.5, 1, 1);
const ROOM_AROUND = camera.roomAround;
const ROOM_IS_LIT = 0.7;
const SUN_IS_LIT = 1.2;
const SHARPEST = 2;

Object.assign(globalThis, { createImageBitmap: undefined });

export interface ModelPickResult {
  name?: string;
  node?: number;
  point?: [number, number, number];
  snapshot?: string;
}

export class Shown {
  readonly moves: boolean;
  isPlaying = false;
  #drawer: WebGLRenderer;
  #scene = new Scene();
  #model: Object3D;
  #nodeIndex = new WeakMap<Object3D, number>();
  #raycaster = new Raycaster();
  #camera = new PerspectiveCamera(SEES_DEGREES);
  #controls: OrbitControls;
  #ball: Sphere;
  #mixer: AnimationMixer;
  #timer = new Timer();
  #isTouched = false;

  static drawer(): WebGLRenderer | null {
    try {
      return new WebGLRenderer({ antialias: true, alpha: true });
    } catch {
      return null;
    }
  }

  static async of(file: ArrayBuffer, drawer: WebGLRenderer, { isWhole }: { isWhole: boolean }): Promise<Shown> {
    return new Shown(await new GLTFLoader().parseAsync(file, ""), drawer, isWhole);
  }

  private constructor({ scene, animations }: GLTF, drawer: WebGLRenderer, isWhole: boolean) {
    this.#drawer = drawer;
    this.#model = scene;
    let nodeCounter = 0;
    scene.traverse((obj) => {
      this.#nodeIndex.set(obj, nodeCounter++);
    });
    drawer.toneMapping = NeutralToneMapping;
    this.#scene.environment = new PMREMGenerator(drawer).fromScene(new RoomEnvironment(), 0.04).texture;
    this.#scene.environmentIntensity = ROOM_IS_LIT;
    this.#ball = new Box3().setFromObject(scene).getBoundingSphere(new Sphere());
    const sun = new DirectionalLight(0xffffff, SUN_IS_LIT);
    sun.position.copy(OVER_THE_SHOULDER);
    sun.target.position.set(0, 0, 0);
    this.#camera.add(sun, sun.target);
    this.#scene.add(scene, this.#camera);
    this.#mixer = new AnimationMixer(scene);
    for (const clip of animations) this.#mixer.clipAction(clip).play();
    this.moves = animations.length > 0;
    this.#mixer.setTime(0);
    this.#controls = new OrbitControls(this.#camera, this.canvas);
    this.#controls.enablePan = isWhole;
    this.#controls.cursorStyle = "grab";
    if (!isWhole) this.canvas.style.touchAction = "pan-y";
    this.#controls.addEventListener("start", () => {
      this.#isTouched = true;
      this.#controls.saveState();
    });
    this.canvas.addEventListener("pointercancel", () => this.#controls.reset());
    this.#controls.addEventListener("change", () => this.#draw());
    this.canvas.addEventListener("webglcontextrestored", () => this.#draw());
  }

  get canvas(): HTMLCanvasElement {
    return this.#drawer.domElement;
  }

  fill(box: HTMLElement) {
    new ResizeObserver(() => {
      const { clientWidth: width, clientHeight: height } = box;
      if (!width || !height) return;
      this.#drawer.setPixelRatio(Math.min(devicePixelRatio, SHARPEST));
      this.#drawer.setSize(width, height);
      this.#camera.aspect = width / height;
      this.#camera.updateProjectionMatrix();
      if (!this.#isTouched) this.#lookAtAll();
      this.#draw();
    }).observe(box);
  }

  playOrPause() {
    this.isPlaying = !this.isPlaying;
    this.#timer.reset();
    this.#drawer.setAnimationLoop(this.isPlaying ? () => this.#step() : null);
  }

  pick(x: number, y: number, withSnapshot: boolean): ModelPickResult | null {
    const rect = this.canvas.getBoundingClientRect();
    if (rect.width <= 0 || rect.height <= 0) return null;
    const ndc = new Vector2((x / rect.width) * 2 - 1, -(y / rect.height) * 2 + 1);
    this.#raycaster.setFromCamera(ndc, this.#camera);
    const hits = this.#raycaster.intersectObjects(this.#model.children, true);
    const first = hits[0];
    const snapshot = withSnapshot ? this.#captureSnapshot(x, y, rect.width, rect.height) : undefined;
    if (!first) return snapshot ? { snapshot } : null;
    let named: Object3D | null = first.object;
    while (named && !named.name && named !== this.#model) named = named.parent;
    const target = named && named.name ? named : first.object;
    const node = this.#nodeIndex.get(target);
    const point: [number, number, number] = [
      Math.round(first.point.x * 1000),
      Math.round(first.point.y * 1000),
      Math.round(first.point.z * 1000),
    ];
    return {
      ...(target.name && { name: target.name }),
      ...(node !== undefined && { node }),
      point,
      ...(snapshot && { snapshot }),
    };
  }

  #captureSnapshot(x: number, y: number, cssWidth: number, cssHeight: number): string | undefined {
    this.#draw();
    const src = this.canvas;
    if (!src.width || !src.height) return undefined;
    const scale = Math.min(1, 960 / Math.max(src.width, src.height));
    const width = Math.max(1, Math.round(src.width * scale));
    const height = Math.max(1, Math.round(src.height * scale));
    const out = document.createElement("canvas");
    out.width = width;
    out.height = height;
    const ctx = out.getContext("2d");
    if (!ctx) return undefined;
    try {
      ctx.drawImage(src, 0, 0, width, height);
      const px = Math.max(0, Math.min(width, (x / cssWidth) * width));
      const py = Math.max(0, Math.min(height, (y / cssHeight) * height));
      const accent = getComputedStyle(document.documentElement).getPropertyValue("--news").trim() || "#e07a5f";
      ctx.strokeStyle = "rgba(0, 0, 0, 0.55)";
      ctx.lineWidth = 4;
      ctx.beginPath();
      ctx.arc(px, py, 12, 0, Math.PI * 2);
      ctx.stroke();
      ctx.strokeStyle = accent;
      ctx.lineWidth = 2.5;
      ctx.beginPath();
      ctx.arc(px, py, 12, 0, Math.PI * 2);
      ctx.stroke();
      ctx.fillStyle = accent;
      ctx.beginPath();
      ctx.arc(px, py, 3.5, 0, Math.PI * 2);
      ctx.fill();
      const url = out.toDataURL("image/png");
      const raw = url.split(";base64,")[1];
      return raw && raw.length <= 450_000 ? raw : undefined;
    } catch {
      return undefined;
    }
  }

  #step() {
    this.#timer.update();
    this.#mixer.update(this.#timer.getDelta());
    this.#draw();
  }

  #draw() {
    this.#drawer.render(this.#scene, this.#camera);
  }

  #lookAtAll() {
    const { center } = this.#ball;
    const radius = this.#ball.radius || 1;
    const half = (SEES_DEGREES * Math.PI) / 360;
    const narrowest = Math.min(half, Math.atan(Math.tan(half) * this.#camera.aspect));
    const away = (radius * ROOM_AROUND) / Math.sin(narrowest);
    this.#camera.near = radius / 100;
    this.#camera.far = away * 20;
    this.#camera.position.copy(center).addScaledVector(FROM, away);
    this.#camera.updateProjectionMatrix();
    this.#controls.target.copy(center);
    this.#controls.minDistance = radius / 20;
    this.#controls.maxDistance = away * 5;
    this.#controls.update();
  }
}
