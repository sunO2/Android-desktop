import * as THREE from "three";
import { OrbitControls } from "three/examples/jsm/controls/OrbitControls.js";
import {
  CSS2DObject,
  CSS2DRenderer,
} from "three/examples/jsm/renderers/CSS2DRenderer.js";
import type { UiNode } from "./types";

export type UiKind = "layout" | "text" | "media" | "web" | "other";

export function uiNodeKind(node: UiNode): UiKind {
  const cls = node.shortClass.toLowerCase();
  if (cls.includes("webview")) {
    return "web";
  }
  if (
    cls.includes("text") ||
    cls.includes("button") ||
    cls.includes("edit") ||
    cls.includes("switch") ||
    cls.includes("checkbox") ||
    cls.includes("toggle")
  ) {
    return "text";
  }
  if (
    cls.includes("image") ||
    cls.includes("icon") ||
    cls.includes("photo") ||
    cls.includes("avatar")
  ) {
    return "media";
  }
  if (
    cls.endsWith("layout") ||
    cls.endsWith("group") ||
    cls.endsWith("view") ||
    cls.includes("recycler") ||
    cls.includes("scroll") ||
    cls.includes("container") ||
    cls.includes("toolbar") ||
    cls.includes("bar")
  ) {
    return "layout";
  }
  return "other";
}

const KIND_COLORS: Record<UiKind, number> = {
  layout: 0x60a5fa,
  text: 0x34d399,
  media: 0xf472b6,
  web: 0xfbbf24,
  other: 0x94a3b8,
};

const BASE_OPACITY: Record<UiKind, number> = {
  layout: 0.12,
  text: 0.3,
  media: 0.3,
  web: 0.28,
  other: 0.22,
};

const THICKNESS: Record<UiKind, number> = {
  layout: 5.2,
  text: 7.4,
  media: 7.0,
  web: 7.4,
  other: 6.2,
};

/** Whether the current WebView can create a WebGL context for the 3D view. */
export function supportsWebGl(): boolean {
  try {
    const canvas = document.createElement("canvas");
    const gl = canvas.getContext("webgl2") || canvas.getContext("webgl");
    if (!gl) {
      return false;
    }
    // Release the probe context immediately: browsers cap live WebGL contexts.
    gl.getExtension("WEBGL_lose_context")?.loseContext();
    return true;
  } catch {
    return false;
  }
}

export type Inspector3DView = {
  position: [number, number, number];
  target: [number, number, number];
};

export type Inspector3DOptions = {
  container: HTMLElement;
  root: UiNode;
  nodes: UiNode[];
  contentUrl: string | null;
  showContent: boolean;
  gap: number;
  selectedId: number | null;
  initialView?: Inspector3DView | null;
  isolate?: boolean;
  onSelect: (nodeId: number) => void;
  onContextSelect?: (nodeId: number) => void;
  onResetView?: () => void;
};

export type Inspector3DController = {
  setGap: (gap: number) => void;
  setSelected: (nodeId: number | null) => void;
  setIsolate: (isolate: boolean) => void;
  setShowContent: (show: boolean) => void;
  resetView: () => void;
  getView: () => Inspector3DView;
  dispose: () => void;
};

type MeshEntry = {
  node: UiNode;
  kind: UiKind;
  width: number;
  height: number;
  thickness: number;
  depthOffset: number;
  baseOpacity: number;
  isContainer: boolean;
  mesh: THREE.Mesh<THREE.BoxGeometry, THREE.MeshStandardMaterial>;
  edges: THREE.LineSegments<THREE.EdgesGeometry, THREE.LineBasicMaterial>;
  textureMat?: THREE.MeshBasicMaterial;
  textureMesh?: THREE.Mesh<THREE.BufferGeometry, THREE.MeshBasicMaterial>;
};

type DepthLabel = {
  depth: number;
  object: CSS2DObject;
  element: HTMLDivElement;
};

type ResetTween = {
  fromPos: THREE.Vector3;
  toPos: THREE.Vector3;
  fromTarget: THREE.Vector3;
  toTarget: THREE.Vector3;
  start: number;
  duration: number;
};

function nodeDetail(node: UiNode): string {
  return (
    node.text ||
    node.contentDesc ||
    (node.resourceId.includes("/")
      ? node.resourceId.split("/").pop() ?? ""
      : node.resourceId)
  );
}

function createRadialGlowTexture(): THREE.CanvasTexture {
  const size = 256;
  const canvas = document.createElement("canvas");
  canvas.width = size;
  canvas.height = size;
  const context = canvas.getContext("2d");
  if (context) {
    const gradient = context.createRadialGradient(
      size / 2,
      size / 2,
      0,
      size / 2,
      size / 2,
      size / 2,
    );
    gradient.addColorStop(0, "rgba(255,255,255,0.9)");
    gradient.addColorStop(0.38, "rgba(255,255,255,0.32)");
    gradient.addColorStop(1, "rgba(255,255,255,0)");
    context.fillStyle = gradient;
    context.fillRect(0, 0, size, size);
  }
  const texture = new THREE.CanvasTexture(canvas);
  texture.colorSpace = THREE.SRGBColorSpace;
  return texture;
}

function buildCropGeometry(
  node: UiNode,
  rootLeft: number,
  rootTop: number,
  rootWidth: number,
  rootHeight: number,
): THREE.BufferGeometry {
  const halfWidth = node.bounds.width / 2;
  const halfHeight = node.bounds.height / 2;
  const positions = new Float32Array([
    -halfWidth,
    halfHeight,
    0,
    halfWidth,
    halfHeight,
    0,
    -halfWidth,
    -halfHeight,
    0,
    halfWidth,
    -halfHeight,
    0,
  ]);
  const u0 = (node.bounds.left - rootLeft) / rootWidth;
  const u1 = (node.bounds.left - rootLeft + node.bounds.width) / rootWidth;
  const vTop = 1 - (node.bounds.top - rootTop) / rootHeight;
  const vBottom =
    1 - (node.bounds.top - rootTop + node.bounds.height) / rootHeight;
  const uvs = new Float32Array([u0, vTop, u1, vTop, u0, vBottom, u1, vBottom]);
  const geometry = new THREE.BufferGeometry();
  geometry.setAttribute("position", new THREE.BufferAttribute(positions, 3));
  geometry.setAttribute("uv", new THREE.BufferAttribute(uvs, 2));
  geometry.setIndex([0, 2, 1, 2, 3, 1]);
  geometry.computeVertexNormals();
  return geometry;
}

/**
 * Real-3D (WebGL / Three.js) UI hierarchy viewport.
 *
 * Returns `null` when WebGL cannot be initialised so the caller can fall back
 * to the CSS-3D DOM renderer.
 */
export function createInspector3D(
  options: Inspector3DOptions,
): Inspector3DController | null {
  const { container, root, nodes, contentUrl } = options;
  if (container.clientWidth === 0 || container.clientHeight === 0) {
    return null;
  }

  let renderer: THREE.WebGLRenderer;
  try {
    renderer = new THREE.WebGLRenderer({
      antialias: true,
      alpha: true,
      powerPreference: "high-performance",
    });
  } catch {
    return null;
  }

  const rootWidth = Math.max(1, root.bounds.width);
  const rootHeight = Math.max(1, root.bounds.height);
  const rootLeft = root.bounds.left;
  const rootTop = root.bounds.top;
  const maxDepth = nodes.reduce(
    (maximum, node) => Math.max(maximum, node.depth),
    0,
  );
  const centerDepth = maxDepth / 2;
  const rootDepthOffset = -centerDepth;

  let currentGap = options.gap;
  let targetGap = options.gap;
  let selectedId: number | null = options.selectedId;
  let isolate = options.isolate === true && selectedId !== null;
  let showContent = options.showContent && Boolean(contentUrl);
  let needsRender = true;
  let resetTween: ResetTween | null = null;

  renderer.setPixelRatio(Math.min(window.devicePixelRatio || 1, 2));
  renderer.setClearColor(0x000000, 0);
  renderer.outputColorSpace = THREE.SRGBColorSpace;
  renderer.toneMapping = THREE.NoToneMapping;
  renderer.domElement.className = "ui3d-canvas";
  container.classList.add("is-webgl");
  container.append(renderer.domElement);

  const labelRenderer = new CSS2DRenderer();
  labelRenderer.domElement.className = "ui3d-labels";
  container.append(labelRenderer.domElement);

  const hoverTip = document.createElement("div");
  hoverTip.className = "ui3d-hover-tip";
  container.append(hoverTip);

  const scene = new THREE.Scene();

  const camera = new THREE.PerspectiveCamera(38, 1, 1, 100000);
  const controls = new OrbitControls(camera, renderer.domElement);
  controls.enableDamping = true;
  controls.dampingFactor = 0.08;
  controls.rotateSpeed = 0.72;
  controls.zoomSpeed = 0.9;
  controls.panSpeed = 0.8;
  controls.screenSpacePanning = true;
  controls.minPolarAngle = 0.08;
  controls.maxPolarAngle = Math.PI * 0.49;

  // Lights: a soft hemisphere fill plus a key light and a cool rim light.
  scene.add(new THREE.HemisphereLight(0xcfe0ff, 0x0b1220, 1.15));
  scene.add(new THREE.AmbientLight(0xffffff, 0.3));
  const keyLight = new THREE.DirectionalLight(0xffffff, 1.7);
  keyLight.position.set(rootWidth * 0.55, rootHeight * 0.85, rootWidth * 0.95);
  scene.add(keyLight);
  const rimLight = new THREE.DirectionalLight(0x7dd3fc, 0.75);
  rimLight.position.set(-rootWidth * 0.8, -rootHeight * 0.3, rootWidth * 0.35);
  scene.add(rimLight);

  // Modelling floor: a horizontal XZ grid far below the UI stack with a soft
  // additive glow underneath it, so the stack reads as a physical object.
  const floorY = -rootHeight / 2 - Math.max(42, rootHeight * 0.14);
  const grid = new THREE.GridHelper(
    Math.max(rootWidth, rootHeight) * 2.4,
    34,
    0x38bdf8,
    0x1e293b,
  );
  {
    const gridMaterial = grid.material as THREE.LineBasicMaterial;
    gridMaterial.transparent = true;
    gridMaterial.opacity = 0.2;
    gridMaterial.depthWrite = false;
  }
  grid.position.set(0, floorY, 0);
  grid.renderOrder = -20;
  scene.add(grid);

  const glowTexture = createRadialGlowTexture();
  const glowMaterial = new THREE.MeshBasicMaterial({
    map: glowTexture,
    color: 0x2563eb,
    transparent: true,
    opacity: 0.48,
    depthWrite: false,
    blending: THREE.AdditiveBlending,
    toneMapped: false,
  });
  const glow = new THREE.Mesh(
    new THREE.PlaneGeometry(
      Math.max(rootWidth, rootHeight) * 1.9,
      Math.max(rootWidth, rootHeight) * 1.5,
    ),
    glowMaterial,
  );
  glow.rotation.x = -Math.PI / 2;
  glow.position.set(0, floorY + 1, -rootWidth * 0.08);
  glow.renderOrder = -30;
  scene.add(glow);

  // Load the native snapshot once and share it between the base plane and the
  // per-layer UV crops.
  let rootTexture: THREE.Texture | null = null;
  if (contentUrl) {
    rootTexture = new THREE.TextureLoader().load(
      contentUrl,
      () => {
        needsRender = true;
      },
      undefined,
      () => {
        needsRender = true;
      },
    );
    rootTexture.colorSpace = THREE.SRGBColorSpace;
    rootTexture.anisotropy = Math.min(
      8,
      renderer.capabilities.getMaxAnisotropy(),
    );
  }

  const entries: MeshEntry[] = [];
  const pickables: THREE.Mesh[] = [];
  const entriesById = new Map<number, MeshEntry>();
  const nodesById = new Map<number, UiNode>();
  for (const node of nodes) {
    nodesById.set(node.id, node);
  }

  for (const node of nodes) {
    if (node.bounds.width <= 0 || node.bounds.height <= 0) {
      continue;
    }
    const width = Math.max(2, node.bounds.width);
    const height = Math.max(2, node.bounds.height);
    const kind = uiNodeKind(node);
    const isContainer = node.children.length > 0;
    const thickness = isContainer ? 5.0 : THICKNESS[kind];
    const baseOpacity = isContainer ? 0.1 : BASE_OPACITY[kind];
    const color = KIND_COLORS[kind];

    const geometry = new THREE.BoxGeometry(width, height, thickness);
    const material = new THREE.MeshStandardMaterial({
      color,
      emissive: color,
      emissiveIntensity: 0.06,
      transparent: true,
      opacity: baseOpacity,
      roughness: 0.4,
      metalness: 0.08,
      depthWrite: false,
      side: THREE.DoubleSide,
    });
    const mesh = new THREE.Mesh(geometry, material);
    mesh.position.set(
      node.bounds.left - rootLeft + node.bounds.width / 2 - rootWidth / 2,
      rootHeight / 2 - (node.bounds.top - rootTop + node.bounds.height / 2),
      (node.depth - centerDepth) * currentGap,
    );
    mesh.userData.nodeId = node.id;
    mesh.renderOrder = 0;

    const edges = new THREE.LineSegments(
      new THREE.EdgesGeometry(geometry),
      new THREE.LineBasicMaterial({
        color,
        transparent: true,
        opacity: 0.85,
        depthWrite: false,
      }),
    );
    edges.renderOrder = 2;
    edges.raycast = () => {};
    mesh.add(edges);
    scene.add(mesh);
    pickables.push(mesh);

    const entry: MeshEntry = {
      node,
      kind,
      width,
      height,
      thickness,
      depthOffset: node.depth - centerDepth,
      baseOpacity,
      isContainer,
      mesh,
      edges,
    };

    // Every View gets a textured plane cropped from the native snapshot so
    // each layer shows its real rendered pixels. Leaf views are opaque;
    // containers are ghosted so the layers inside remain readable, and the
    // selected container becomes fully textured.
    if (
      rootTexture &&
      node.bounds.width >= 4 &&
      node.bounds.height >= 4
    ) {
      const textureMaterial = new THREE.MeshBasicMaterial({
        map: rootTexture,
        transparent: true,
        opacity: isContainer ? 0.2 : 0.94,
        side: THREE.DoubleSide,
        toneMapped: false,
        depthWrite: false,
      });
      const textureMesh = new THREE.Mesh(
        buildCropGeometry(node, rootLeft, rootTop, rootWidth, rootHeight),
        textureMaterial,
      );
      textureMesh.position.z = thickness / 2 + 0.55;
      textureMesh.visible = showContent;
      textureMesh.renderOrder = 1;
      textureMesh.raycast = () => {};
      mesh.add(textureMesh);
      entry.textureMat = textureMaterial;
      entry.textureMesh = textureMesh;
    }

    entries.push(entry);
    entriesById.set(node.id, entry);
  }

  // Full native snapshot as the base plane of the stack, slightly behind the
  // root container layer.
  let snapshotMesh: THREE.Mesh<
    THREE.PlaneGeometry,
    THREE.MeshBasicMaterial
  > | null = null;
  let snapshotBorder: THREE.LineLoop<
    THREE.BufferGeometry,
    THREE.LineBasicMaterial
  > | null = null;
  if (rootTexture) {
    const snapshotMaterial = new THREE.MeshBasicMaterial({
      map: rootTexture,
      transparent: true,
      side: THREE.DoubleSide,
      toneMapped: false,
      depthWrite: false,
    });
    snapshotMesh = new THREE.Mesh(
      new THREE.PlaneGeometry(rootWidth, rootHeight),
      snapshotMaterial,
    );
    snapshotMesh.position.z = rootDepthOffset * currentGap - 2.4;
    snapshotMesh.visible = showContent;
    snapshotMesh.renderOrder = -5;
    scene.add(snapshotMesh);

    const halfWidth = rootWidth / 2 + 2;
    const halfHeight = rootHeight / 2 + 2;
    snapshotBorder = new THREE.LineLoop(
      new THREE.BufferGeometry().setFromPoints([
        new THREE.Vector3(-halfWidth, halfHeight, 0.1),
        new THREE.Vector3(halfWidth, halfHeight, 0.1),
        new THREE.Vector3(halfWidth, -halfHeight, 0.1),
        new THREE.Vector3(-halfWidth, -halfHeight, 0.1),
      ]),
      new THREE.LineBasicMaterial({
        color: 0x7dd3fc,
        transparent: true,
        opacity: 0.45,
        depthWrite: false,
      }),
    );
    snapshotBorder.renderOrder = 2;
    snapshotMesh.add(snapshotBorder);
  }

  // Depth ruler on the left edge of the stack: every depth level gets a tick
  // and a small CSS2D label so the exploded Z hierarchy is easy to read.
  const showRuler = maxDepth <= 28;
  const rulerX = -rootWidth / 2 - 28;
  const rulerY = -rootHeight / 2 - 10;
  const depthLabels: DepthLabel[] = [];
  let ruler: THREE.LineSegments<
    THREE.BufferGeometry,
    THREE.LineBasicMaterial
  > | null = null;
  if (showRuler) {
    const rulerGeometry = new THREE.BufferGeometry();
    rulerGeometry.setAttribute(
      "position",
      new THREE.BufferAttribute(
        new Float32Array((2 + (maxDepth + 1) * 2) * 3),
        3,
      ),
    );
    ruler = new THREE.LineSegments(
      rulerGeometry,
      new THREE.LineBasicMaterial({
        color: 0x38bdf8,
        transparent: true,
        opacity: 0.55,
        depthWrite: false,
        depthTest: false,
      }),
    );
    ruler.frustumCulled = false;
    ruler.renderOrder = 3;
    scene.add(ruler);
    for (let depth = 0; depth <= maxDepth; depth++) {
      const element = document.createElement("div");
      element.className = "ui3d-depth-label";
      element.textContent = `D${depth}`;
      const object = new CSS2DObject(element);
      object.center.set(1, 0.5);
      object.position.set(rulerX - 8, rulerY, 0);
      scene.add(object);
      depthLabels.push({ depth, object, element });
    }
  }

  // Highlighted root -> selected layer path through the 3D stack.
  const pathGeometry = new THREE.BufferGeometry();
  const pathLine = new THREE.Line(
    pathGeometry,
    new THREE.LineBasicMaterial({
      color: 0x7dd3fc,
      transparent: true,
      opacity: 0.9,
      depthTest: false,
      depthWrite: false,
    }),
  );
  pathLine.frustumCulled = false;
  pathLine.renderOrder = 998;
  pathLine.visible = false;
  scene.add(pathLine);
  let pathDepths: number[] = [];

  // Selection outline: a unit wire box attached to the selected slab.
  const selectionOutline = new THREE.LineSegments(
    new THREE.EdgesGeometry(new THREE.BoxGeometry(1, 1, 1)),
    new THREE.LineBasicMaterial({
      color: 0xffffff,
      transparent: true,
      opacity: 1,
      depthTest: false,
      depthWrite: false,
    }),
  );
  selectionOutline.renderOrder = 999;
  selectionOutline.raycast = () => {};
  selectionOutline.visible = false;

  let labelObject: CSS2DObject | null = null;

  const applyRuler = (gap: number) => {
    if (!ruler) {
      return;
    }
    const attribute = ruler.geometry.getAttribute(
      "position",
    ) as THREE.BufferAttribute;
    const array = attribute.array as Float32Array;
    let index = 0;
    array[index++] = rulerX;
    array[index++] = rulerY;
    array[index++] = (0 - centerDepth) * gap;
    array[index++] = rulerX;
    array[index++] = rulerY;
    array[index++] = (maxDepth - centerDepth) * gap;
    for (let depth = 0; depth <= maxDepth; depth++) {
      const z = (depth - centerDepth) * gap;
      array[index++] = rulerX;
      array[index++] = rulerY;
      array[index++] = z;
      array[index++] = rulerX + 10;
      array[index++] = rulerY;
      array[index++] = z;
      depthLabels[depth].object.position.z = z;
    }
    attribute.needsUpdate = true;
  };

  const applyPathGap = (gap: number) => {
    if (!pathLine.visible || pathDepths.length === 0) {
      return;
    }
    const attribute = pathGeometry.getAttribute("position") as
      | THREE.BufferAttribute
      | undefined;
    if (!attribute) {
      return;
    }
    const array = attribute.array as Float32Array;
    for (let i = 0; i < pathDepths.length; i++) {
      array[i * 3 + 2] = pathDepths[i] * gap;
    }
    attribute.needsUpdate = true;
  };

  const applyGap = (gap: number) => {
    for (const entry of entries) {
      entry.mesh.position.z = entry.depthOffset * gap;
    }
    if (snapshotMesh) {
      snapshotMesh.position.z = rootDepthOffset * gap - 2.4;
    }
    applyRuler(gap);
    applyPathGap(gap);
  };
  applyGap(currentGap);

  const updateSelection = (id: number | null) => {
    selectedId = id;
    const active = id !== null;
    const effectiveIsolate = isolate && active;
    const subtree = effectiveIsolate
      ? (() => {
          const ids = new Set<number>();
          if (id === null) {
            return ids;
          }
          ids.add(id);
          const rootNode = nodesById.get(id);
          if (rootNode) {
            const stack = [...rootNode.children];
            while (stack.length > 0) {
              const node = stack.pop();
              if (!node || ids.has(node.id)) {
                continue;
              }
              ids.add(node.id);
              stack.push(...node.children);
            }
          }
          return ids;
        })()
      : null;
    const defaultFactor = showContent ? 1 : 1.5;
    for (const entry of entries) {
      const selected = entry.node.id === id;
      const inSubtree = subtree === null || subtree.has(entry.node.id);
      entry.mesh.visible = inSubtree;
      if (entry.textureMesh) {
        entry.textureMesh.visible = showContent && inSubtree;
      }
      if (!inSubtree) {
        continue;
      }
      const material = entry.mesh.material;
      let slabOpacity: number;
      let edgeOpacity: number;
      let emissive: number;
      let textureOpacity: number;
      if (selected) {
        slabOpacity = entry.isContainer
          ? Math.max(0.2, entry.baseOpacity * 1.4)
          : Math.min(0.5, entry.baseOpacity * 1.7);
        edgeOpacity = 1;
        emissive = 0.7;
        textureOpacity = entry.isContainer ? 0.95 : 1;
      } else if (effectiveIsolate) {
        slabOpacity = Math.min(0.32, entry.baseOpacity * 1.2 * defaultFactor);
        edgeOpacity = 0.55;
        emissive = 0.12;
        textureOpacity = entry.isContainer ? 0.5 : 0.9;
      } else if (active) {
        slabOpacity = entry.baseOpacity * 0.16 * defaultFactor;
        edgeOpacity = 0.1;
        emissive = 0.02;
        textureOpacity = entry.isContainer ? 0.02 : 0.055;
      } else {
        slabOpacity = Math.min(0.45, entry.baseOpacity * defaultFactor);
        edgeOpacity = 0.82;
        emissive = 0.06;
        textureOpacity = entry.isContainer ? 0.2 : 0.94;
      }
      material.opacity = slabOpacity;
      material.emissiveIntensity = emissive;
      entry.edges.material.opacity = edgeOpacity;
      entry.edges.material.color.setHex(
        selected ? 0xffffff : KIND_COLORS[entry.kind],
      );
      if (entry.textureMat) {
        entry.textureMat.opacity = showContent ? textureOpacity : 0;
      }
    }
    if (snapshotMesh) {
      snapshotMesh.visible = showContent && !effectiveIsolate;
    }

    labelObject?.removeFromParent();
    labelObject = null;
    selectionOutline.removeFromParent();
    selectionOutline.visible = false;
    pathLine.visible = false;
    pathDepths = [];

    const selectedDepth = id !== null ? (nodesById.get(id)?.depth ?? -1) : -1;
    for (const label of depthLabels) {
      label.element.classList.toggle("is-active", label.depth === selectedDepth);
    }

    if (id !== null) {
      const entry = entriesById.get(id);
      if (entry) {
        entry.mesh.add(selectionOutline);
        selectionOutline.scale.set(
          (entry.width + 5) / entry.width,
          (entry.height + 5) / entry.height,
          (entry.thickness + 3) / entry.thickness,
        );
        selectionOutline.visible = true;

        const node = entry.node;
        const label = document.createElement("div");
        label.className = "ui3d-label3d";
        const title = document.createElement("strong");
        title.textContent = node.shortClass;
        label.append(title);
        const detail = nodeDetail(node);
        if (detail) {
          const span = document.createElement("span");
          span.textContent = detail.length > 42 ? `${detail.slice(0, 41)}…` : detail;
          label.append(span);
        }
        const meta = document.createElement("em");
        meta.textContent = `D${node.depth} · ${node.bounds.width}×${node.bounds.height}`;
        label.append(meta);
        const object = new CSS2DObject(label);
        object.center.set(0.5, 1);
        object.position.set(0, entry.height / 2 + 10, entry.thickness / 2 + 1.5);
        entry.mesh.add(object);
        labelObject = object;
      }

      const chain: UiNode[] = [];
      const seen = new Set<number>();
      let cursor = nodesById.get(id);
      while (cursor && !seen.has(cursor.id)) {
        seen.add(cursor.id);
        chain.push(cursor);
        cursor =
          cursor.parentId !== null ? nodesById.get(cursor.parentId) : undefined;
      }
      if (chain.length >= 2 && !effectiveIsolate) {
        chain.reverse();
        pathDepths = chain.map((node) => node.depth - centerDepth);
        const positions = new Float32Array(chain.length * 3);
        chain.forEach((node, index) => {
          positions[index * 3] =
            node.bounds.left -
            rootLeft +
            node.bounds.width / 2 -
            rootWidth / 2;
          positions[index * 3 + 1] =
            rootHeight / 2 -
            (node.bounds.top - rootTop + node.bounds.height / 2);
          positions[index * 3 + 2] = (node.depth - centerDepth) * currentGap;
        });
        pathGeometry.setAttribute(
          "position",
          new THREE.BufferAttribute(positions, 3),
        );
        pathGeometry.setDrawRange(0, chain.length);
        pathLine.visible = true;
      }
    }
    needsRender = true;
  };

  // Camera fit.
  const depthSpan = maxDepth * currentGap + 24;
  const radius =
    0.5 * Math.sqrt(rootWidth * rootWidth + rootHeight * rootHeight + depthSpan * depthSpan);
  const homePosition = new THREE.Vector3();
  const homeTarget = new THREE.Vector3(0, 0, 0);
  let viewportWidth = 0;
  let viewportHeight = 0;

  const updateHome = () => {
    const verticalFov = THREE.MathUtils.degToRad(camera.fov);
    const horizontalFov = 2 * Math.atan(Math.tan(verticalFov / 2) * camera.aspect);
    const halfMin = Math.min(verticalFov, horizontalFov) / 2;
    const distance = (radius / Math.sin(halfMin)) * 1.08;
    homePosition
      .set(0.58, 0.52, 1.18)
      .normalize()
      .multiplyScalar(distance)
      .add(homeTarget);
    controls.minDistance = radius * 0.28;
    controls.maxDistance = radius * 4.5;
    camera.near = Math.max(1, distance / 500);
    camera.far = distance * 12 + 1000;
    camera.updateProjectionMatrix();
  };

  const resize = (force = false) => {
    const width = Math.max(1, container.clientWidth);
    const height = Math.max(1, container.clientHeight);
    if (!force && width === viewportWidth && height === viewportHeight) {
      return;
    }
    viewportWidth = width;
    viewportHeight = height;
    renderer.setSize(width, height, false);
    labelRenderer.setSize(width, height);
    camera.aspect = width / height;
    updateHome();
    needsRender = true;
  };
  resize(true);
  if (options.initialView) {
    camera.position.fromArray(options.initialView.position);
    controls.target.fromArray(options.initialView.target);
  } else {
    camera.position.copy(homePosition);
    controls.target.copy(homeTarget);
  }
  camera.lookAt(controls.target);
  controls.update();
  camera.updateProjectionMatrix();

  // Selection label and interactions.
  updateSelection(selectedId);

  const raycaster = new THREE.Raycaster();
  const pointerNdc = new THREE.Vector2();
  const pickAt = (clientX: number, clientY: number): number | null => {
    const rect = renderer.domElement.getBoundingClientRect();
    if (rect.width === 0 || rect.height === 0) {
      return null;
    }
    pointerNdc.x = ((clientX - rect.left) / rect.width) * 2 - 1;
    pointerNdc.y = -((clientY - rect.top) / rect.height) * 2 + 1;
    raycaster.setFromCamera(pointerNdc, camera);
    const hits = raycaster.intersectObjects(pickables, false);
    // Transparent container slabs cover their children, so prefer the smallest
    // (normally deepest leaf) hit and break ties by stack depth.
    let bestId: number | null = null;
    let bestArea = Number.POSITIVE_INFINITY;
    let bestDepth = -1;
    for (const hit of hits) {
      const nodeId = hit.object.userData.nodeId;
      if (nodeId === undefined) {
        continue;
      }
      const entry = entriesById.get(Number(nodeId));
      if (!entry) {
        continue;
      }
      const area = entry.width * entry.height;
      if (area < bestArea - 0.5 || (Math.abs(area - bestArea) <= 0.5 && entry.node.depth > bestDepth)) {
        bestId = entry.node.id;
        bestArea = area;
        bestDepth = entry.node.depth;
      }
    }
    return bestId;
  };

  const updateHover = (event: PointerEvent) => {
    const nodeId = pickAt(event.clientX, event.clientY);
    if (nodeId === null) {
      hoverTip.style.display = "none";
      renderer.domElement.style.cursor = "grab";
      return;
    }
    const entry = entriesById.get(nodeId);
    if (!entry) {
      hoverTip.style.display = "none";
      return;
    }
    const node = entry.node;
    const detail = nodeDetail(node);
    hoverTip.textContent = `${node.shortClass}${detail ? ` · ${detail}` : ""} · ${node.bounds.width}×${node.bounds.height} · D${node.depth}`;
    const rect = container.getBoundingClientRect();
    const localX = event.clientX - rect.left;
    const localY = event.clientY - rect.top;
    hoverTip.style.left = `${Math.min(localX, Math.max(0, rect.width - 250))}px`;
    hoverTip.style.top = `${Math.min(localY, Math.max(0, rect.height - 52))}px`;
    hoverTip.style.display = "block";
    renderer.domElement.style.cursor = "pointer";
  };

  let pointerDown: { x: number; y: number; id: number } | null = null;
  let rightDown: { x: number; y: number; id: number; moved: boolean } | null = null;
  let dragMoved = false;
  const onPointerDown = (event: PointerEvent) => {
    if (event.button === 2) {
      rightDown = {
        x: event.clientX,
        y: event.clientY,
        id: event.pointerId,
        moved: false,
      };
      hoverTip.style.display = "none";
      return;
    }
    if (event.button !== 0) {
      return;
    }
    pointerDown = { x: event.clientX, y: event.clientY, id: event.pointerId };
    dragMoved = false;
    resetTween = null;
    hoverTip.style.display = "none";
  };
  const onPointerMove = (event: PointerEvent) => {
    if (rightDown && rightDown.id === event.pointerId) {
      if (
        Math.abs(event.clientX - rightDown.x) +
          Math.abs(event.clientY - rightDown.y) >
        4
      ) {
        rightDown.moved = true;
      }
      return;
    }
    if (pointerDown && pointerDown.id === event.pointerId) {
      const dx = event.clientX - pointerDown.x;
      const dy = event.clientY - pointerDown.y;
      if (Math.abs(dx) + Math.abs(dy) > 4) {
        dragMoved = true;
        hoverTip.style.display = "none";
      }
    }
    if (!dragMoved) {
      updateHover(event);
    }
  };
  const onPointerUp = (event: PointerEvent) => {
    if (rightDown && rightDown.id === event.pointerId) {
      const moved = rightDown.moved;
      rightDown = null;
      if (!moved) {
        const nodeId = pickAt(event.clientX, event.clientY);
        if (nodeId !== null) {
          options.onContextSelect?.(nodeId);
        }
      }
      return;
    }
    if (!pointerDown || pointerDown.id !== event.pointerId) {
      return;
    }
    const moved = dragMoved;
    pointerDown = null;
    if (!moved) {
      const nodeId = pickAt(event.clientX, event.clientY);
      if (nodeId !== null) {
        options.onSelect(nodeId);
      }
    }
  };
  const onPointerLeave = () => {
    hoverTip.style.display = "none";
    renderer.domElement.style.cursor = "grab";
  };
  const onPointerCancel = () => {
    pointerDown = null;
    rightDown = null;
    hoverTip.style.display = "none";
  };
  const onDoubleClick = () => {
    if (options.onResetView) {
      options.onResetView();
    } else {
      resetView();
    }
  };
  const onContextMenu = (event: MouseEvent) => {
    // Right-drag is OrbitControls pan; keep the browser context menu away.
    event.preventDefault();
  };

  function resetView(): void {
    resetTween = {
      fromPos: camera.position.clone(),
      toPos: homePosition.clone(),
      fromTarget: controls.target.clone(),
      toTarget: homeTarget.clone(),
      start: performance.now(),
      duration: 460,
    };
    needsRender = true;
  }

  renderer.domElement.addEventListener("pointerdown", onPointerDown);
  renderer.domElement.addEventListener("pointermove", onPointerMove);
  renderer.domElement.addEventListener("pointerup", onPointerUp);
  renderer.domElement.addEventListener("pointercancel", onPointerCancel);
  renderer.domElement.addEventListener("pointerleave", onPointerLeave);
  renderer.domElement.addEventListener("dblclick", onDoubleClick);
  renderer.domElement.addEventListener("contextmenu", onContextMenu);
  controls.addEventListener("change", () => {
    needsRender = true;
  });

  const observer =
    typeof ResizeObserver !== "undefined"
      ? new ResizeObserver(() => {
          resize();
        })
      : null;
  observer?.observe(container);

  let disposed = false;
  let raf = 0;
  let lastTime = performance.now();
  const frame = (now: number) => {
    if (disposed) {
      return;
    }
    raf = window.requestAnimationFrame(frame);
    const dt = Math.min(0.05, Math.max(0.001, (now - lastTime) / 1000));
    lastTime = now;

    if (Math.abs(currentGap - targetGap) > 0.01) {
      const factor = 1 - Math.exp(-dt * 11);
      currentGap += (targetGap - currentGap) * factor;
      if (Math.abs(currentGap - targetGap) <= 0.01) {
        currentGap = targetGap;
      }
      applyGap(currentGap);
      needsRender = true;
    }

    if (resetTween) {
      const t = Math.min(1, (now - resetTween.start) / resetTween.duration);
      const eased = 1 - Math.pow(1 - t, 3);
      camera.position.lerpVectors(resetTween.fromPos, resetTween.toPos, eased);
      controls.target.lerpVectors(resetTween.fromTarget, resetTween.toTarget, eased);
      camera.lookAt(controls.target);
      if (t >= 1) {
        resetTween = null;
        controls.update();
      }
      needsRender = true;
    } else {
      const damped = controls.update();
      if (damped) {
        needsRender = true;
      }
    }

    if (needsRender) {
      renderer.render(scene, camera);
      labelRenderer.render(scene, camera);
      needsRender = false;
    }
  };
  raf = window.requestAnimationFrame(frame);

  return {
    setGap(gap: number) {
      targetGap = gap;
      needsRender = true;
    },
    setSelected(nodeId: number | null) {
      if (selectedId === nodeId) {
        return;
      }
      updateSelection(nodeId);
    },
    setIsolate(value: boolean) {
      isolate = value && selectedId !== null;
      updateSelection(selectedId);
    },
    setShowContent(show: boolean) {
      showContent = show && Boolean(contentUrl);
      updateSelection(selectedId);
      needsRender = true;
    },
    resetView,
    getView() {
      return {
        position: camera.position.toArray(),
        target: controls.target.toArray(),
      };
    },
    dispose() {
      if (disposed) {
        return;
      }
      disposed = true;
      window.cancelAnimationFrame(raf);
      observer?.disconnect();
      controls.dispose();
      renderer.domElement.removeEventListener("pointerdown", onPointerDown);
      renderer.domElement.removeEventListener("pointermove", onPointerMove);
      renderer.domElement.removeEventListener("pointerup", onPointerUp);
      renderer.domElement.removeEventListener("pointercancel", onPointerCancel);
      renderer.domElement.removeEventListener("pointerleave", onPointerLeave);
      renderer.domElement.removeEventListener("dblclick", onDoubleClick);
      renderer.domElement.removeEventListener("contextmenu", onContextMenu);
      labelObject?.removeFromParent();
      for (const label of depthLabels) {
        label.object.removeFromParent();
      }
      if (ruler) {
        ruler.geometry.dispose();
        ruler.material.dispose();
      }
      pathLine.removeFromParent();
      pathGeometry.dispose();
      (pathLine.material as THREE.Material).dispose();
      selectionOutline.removeFromParent();
      selectionOutline.geometry.dispose();
      (selectionOutline.material as THREE.Material).dispose();
      for (const entry of entries) {
        entry.mesh.geometry.dispose();
        entry.mesh.material.dispose();
        entry.edges.geometry.dispose();
        entry.edges.material.dispose();
        if (entry.textureMesh) {
          entry.textureMesh.geometry.dispose();
        }
        entry.textureMat?.dispose();
      }
      if (snapshotMesh) {
        snapshotMesh.geometry.dispose();
        snapshotMesh.material.dispose();
      }
      if (snapshotBorder) {
        snapshotBorder.geometry.dispose();
        snapshotBorder.material.dispose();
      }
      rootTexture?.dispose();
      glow.geometry.dispose();
      glowMaterial.dispose();
      glowTexture.dispose();
      grid.geometry.dispose();
      const gridMaterial = grid.material as THREE.Material;
      gridMaterial.dispose();
      renderer.dispose();
      renderer.forceContextLoss();
      renderer.domElement.remove();
      labelRenderer.domElement.remove();
      hoverTip.remove();
      container.classList.remove("is-webgl");
    },
  };
}
