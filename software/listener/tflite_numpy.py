"""A small TFLite interpreter in NumPy for microWakeWord streaming models.

Runs what microWakeWord's streaming models use:
FULLY_CONNECTED, DEPTHWISE_CONV_2D, CONV_2D, ADD, MINIMUM, MAXIMUM, CONCATENATION, RESHAPE,
STRIDED_SLICE, LOGISTIC, QUANTIZE, DEQUANTIZE, and the resource variables that carry the streaming
state (CALL_ONCE, VAR_HANDLE, READ_VARIABLE, ASSIGN_VARIABLE). An unknown op raises at load so an
unsupported model is refused rather than mis-scored.

Standard library and NumPy only.
"""

from __future__ import annotations

import struct
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any

import numpy as np

# TensorType (schema.fbs)
_DTYPES: dict[int, Any] = {
    0: np.float32,
    1: np.float16,
    2: np.int32,
    3: np.uint8,
    4: np.int64,
    6: np.bool_,
    7: np.int16,
    9: np.int8,
    13: np.object_,
}
_INT_RANGES = {np.int8: (-128, 127), np.uint8: (0, 255), np.int16: (-32768, 32767)}
# BuiltinOperator (schema.fbs)
OPS = {
    0: "ADD",
    2: "CONCATENATION",
    3: "CONV_2D",
    4: "DEPTHWISE_CONV_2D",
    6: "DEQUANTIZE",
    9: "FULLY_CONNECTED",
    14: "LOGISTIC",
    22: "RESHAPE",
    45: "STRIDED_SLICE",
    55: "MAXIMUM",
    57: "MINIMUM",
    114: "QUANTIZE",
    129: "CALL_ONCE",
    142: "VAR_HANDLE",
    143: "READ_VARIABLE",
    144: "ASSIGN_VARIABLE",
}


class UnsupportedModel(ValueError):
    pass


# --- FlatBuffer reading -------------------------------------------------------------------------------------------


class _Table:
    """One FlatBuffer table: `field n` is vtable slot n."""

    def __init__(self, buf: bytes, pos: int) -> None:
        self.buf, self.pos = buf, pos
        vt = pos - struct.unpack_from("<i", buf, pos)[0]
        self._vt, self._vt_len = vt, struct.unpack_from("<H", buf, vt)[0]

    def _off(self, slot: int) -> int:
        at = 4 + 2 * slot
        if at >= self._vt_len:
            return 0
        return struct.unpack_from("<H", self.buf, self._vt + at)[0]

    def scalar(self, slot: int, fmt: str, default: Any = 0) -> Any:
        off = self._off(slot)
        return struct.unpack_from("<" + fmt, self.buf, self.pos + off)[0] if off else default

    def _deref(self, slot: int) -> int | None:
        off = self._off(slot)
        if not off:
            return None
        at = self.pos + off
        return at + struct.unpack_from("<I", self.buf, at)[0]

    def table(self, slot: int) -> _Table | None:
        at = self._deref(slot)
        return _Table(self.buf, at) if at is not None else None

    def vector(self, slot: int, fmt: str) -> list[Any]:
        at = self._deref(slot)
        if at is None:
            return []
        n = struct.unpack_from("<I", self.buf, at)[0]
        return list(struct.unpack_from(f"<{n}{fmt}", self.buf, at + 4)) if n else []

    def raw(self, slot: int) -> bytes:
        at = self._deref(slot)
        if at is None:
            return b""
        n = struct.unpack_from("<I", self.buf, at)[0]
        return bytes(self.buf[at + 4 : at + 4 + n])

    def tables(self, slot: int) -> list[_Table]:
        at = self._deref(slot)
        if at is None:
            return []
        n = struct.unpack_from("<I", self.buf, at)[0]
        out = []
        for i in range(n):
            el = at + 4 + 4 * i
            out.append(_Table(self.buf, el + struct.unpack_from("<I", self.buf, el)[0]))
        return out

    def string(self, slot: int) -> str:
        return self.raw(slot).decode("utf-8", "replace")


@dataclass
class _Tensor:
    shape: tuple[int, ...]
    dtype: Any
    name: str
    scales: np.ndarray
    zero_points: np.ndarray
    qdim: int
    const: np.ndarray | None  # real-valued constant (weights, biases, shapes)

    @property
    def quantized(self) -> bool:
        return self.scales.size > 0 and self.dtype in (np.int8, np.uint8, np.int16, np.int32)


@dataclass
class _Op:
    name: str
    inputs: list[int]
    outputs: list[int]
    options: _Table | None


@dataclass
class _Graph:
    tensors: list[_Tensor]
    inputs: list[int]
    outputs: list[int]
    ops: list[_Op]
    values: dict[int, np.ndarray] = field(default_factory=dict)


def _parse(buf: bytes) -> list[_Graph]:
    model = _Table(buf, struct.unpack_from("<I", buf, 0)[0])
    codes = []
    for oc in model.tables(1):
        code = max(int(oc.scalar(0, "b", 0)), int(oc.scalar(3, "i", 0)))  # deprecated_builtin_code, builtin_code
        codes.append(code)
    buffers = []
    for b in model.tables(4):
        data = b.raw(0)
        offset, size = b.scalar(1, "Q", 0), b.scalar(2, "Q", 0)
        if not data and offset > 1 and size:
            data = bytes(buf[offset : offset + size])
        buffers.append(data)
    graphs = []
    for sg in model.tables(2):
        tensors = []
        for t in sg.tables(0):
            dtype = _DTYPES.get(int(t.scalar(1, "b", 0)))
            if dtype is None:
                raise UnsupportedModel(f"tensor type {t.scalar(1, 'b', 0)} is not supported")
            shape = tuple(int(x) for x in t.vector(0, "i"))
            q = t.table(4)
            scales = np.asarray(q.vector(2, "f") if q else [], dtype=np.float64)
            zps = np.asarray(q.vector(3, "q") if q else [], dtype=np.int64)
            qdim = int(q.scalar(6, "i", 0)) if q else 0
            buf_idx = t.scalar(2, "I", 0)
            data = buffers[buf_idx] if buf_idx < len(buffers) else b""
            tensor = _Tensor(shape, dtype, t.string(3), scales, zps, qdim, None)
            if data and dtype is not np.object_:
                arr = np.frombuffer(data, dtype=dtype).reshape(shape if shape else ())
                tensor.const = _dequantize(arr, tensor)
            tensors.append(tensor)
        ops = []
        for o in sg.tables(3):
            code = codes[o.scalar(0, "I", 0)]
            name = OPS.get(code)
            if name is None:
                raise UnsupportedModel(f"operator {code} is not supported by the NumPy interpreter")
            ops.append(_Op(name, [int(x) for x in o.vector(1, "i")], [int(x) for x in o.vector(2, "i")], o.table(4)))
        graphs.append(_Graph(tensors, [int(x) for x in sg.vector(1, "i")], [int(x) for x in sg.vector(2, "i")], ops))
    return graphs


# --- arithmetic ---------------------------------------------------------------------------------------------------


def _broadcast(values: np.ndarray, tensor: _Tensor) -> tuple[np.ndarray, np.ndarray]:
    """Scale and zero point shaped to broadcast along the quantised dimension (per-channel) or as scalars."""
    if tensor.scales.size <= 1:
        zp = tensor.zero_points[0] if tensor.zero_points.size else 0
        return np.float64(tensor.scales[0]), np.float64(zp)
    shape = [1] * max(values.ndim, 1)
    shape[tensor.qdim] = tensor.scales.size
    zps = tensor.zero_points if tensor.zero_points.size == tensor.scales.size else np.zeros(tensor.scales.size)
    return tensor.scales.reshape(shape), zps.reshape(shape).astype(np.float64)


def _dequantize(arr: np.ndarray, tensor: _Tensor) -> np.ndarray:
    if not tensor.quantized:
        return arr.astype(np.float64) if arr.dtype != np.int32 or tensor.scales.size else arr.copy()
    scale, zp = _broadcast(arr, tensor)
    return (arr.astype(np.float64) - zp) * scale


def _requantize(real: np.ndarray, tensor: _Tensor) -> np.ndarray:
    """The real values the tensor's integer type can hold: rounded to its scale, clipped to its range."""
    if not tensor.quantized or tensor.dtype not in _INT_RANGES:
        return real
    lo, hi = _INT_RANGES[tensor.dtype]
    scale, zp = _broadcast(real, tensor)
    q = np.clip(np.round(real / scale) + zp, lo, hi)
    return (q - zp) * scale


def _to_storage(real: np.ndarray, tensor: _Tensor) -> np.ndarray:
    if not tensor.quantized or tensor.dtype not in _INT_RANGES:
        return real.astype(tensor.dtype)
    lo, hi = _INT_RANGES[tensor.dtype]
    scale, zp = _broadcast(real, tensor)
    return np.clip(np.round(real / scale) + zp, lo, hi).astype(tensor.dtype)


def _activation(x: np.ndarray, kind: int) -> np.ndarray:
    if kind == 1:
        return np.maximum(x, 0.0)
    if kind == 2:
        return np.clip(x, -1.0, 1.0)
    if kind == 3:
        return np.clip(x, 0.0, 6.0)
    if kind == 4:
        return np.tanh(x)
    return x


def _same_pad(size: int, k: int, stride: int, dilation: int) -> tuple[int, int]:
    eff = (k - 1) * dilation + 1
    out = (size + stride - 1) // stride
    total = max(0, (out - 1) * stride + eff - size)
    return total // 2, total - total // 2


def _conv(x: np.ndarray, w: np.ndarray, b: np.ndarray | None, opts: _Table | None, depthwise: bool) -> np.ndarray:
    """NHWC convolution. Depthwise filters are [1, kh, kw, C*m]; regular ones [out, kh, kw, in]."""
    if depthwise:
        padding, sw, sh = opts.scalar(0, "b", 0), opts.scalar(1, "i", 1), opts.scalar(2, "i", 1)
        mult, act = opts.scalar(3, "i", 1), opts.scalar(4, "b", 0)
        dw, dh = opts.scalar(5, "i", 1), opts.scalar(6, "i", 1)
    else:
        padding, sw, sh = opts.scalar(0, "b", 0), opts.scalar(1, "i", 1), opts.scalar(2, "i", 1)
        act, dw, dh = opts.scalar(3, "b", 0), opts.scalar(4, "i", 1), opts.scalar(5, "i", 1)
        mult = 1
    n, h, wd, _ = x.shape
    kh, kw = w.shape[1], w.shape[2]
    if padding == 0:  # SAME
        pt, pb = _same_pad(h, kh, sh, dh)
        pl, pr = _same_pad(wd, kw, sw, dw)
        x = np.pad(x, ((0, 0), (pt, pb), (pl, pr), (0, 0)))
        h, wd = x.shape[1], x.shape[2]
    oh = (h - ((kh - 1) * dh + 1)) // sh + 1
    ow = (wd - ((kw - 1) * dw + 1)) // sw + 1
    cout = w.shape[3] if depthwise else w.shape[0]
    out = np.zeros((n, oh, ow, cout), dtype=np.float64)
    for i in range(kh):
        for j in range(kw):
            patch = x[:, i * dh : i * dh + (oh - 1) * sh + 1 : sh, j * dw : j * dw + (ow - 1) * sw + 1 : sw, :]
            if depthwise:
                out += np.repeat(patch, mult, axis=3) * w[0, i, j, :]
            else:
                out += np.einsum("nhwc,oc->nhwo", patch, w[:, i, j, :])
    if b is not None:
        out += b
    return _activation(out, act)


def _strided_slice(
    x: np.ndarray, begin: np.ndarray, end: np.ndarray, strides: np.ndarray, opts: _Table | None
) -> np.ndarray:
    begin_mask = opts.scalar(0, "i", 0) if opts else 0
    end_mask = opts.scalar(1, "i", 0) if opts else 0
    ellipsis, new_axis = (opts.scalar(2, "i", 0), opts.scalar(3, "i", 0)) if opts else (0, 0)
    shrink = opts.scalar(4, "i", 0) if opts else 0
    if ellipsis or new_axis:
        raise UnsupportedModel("STRIDED_SLICE with ellipsis/new-axis masks")
    index: list[int | slice] = []
    for d in range(len(begin)):
        s = int(strides[d]) or 1
        if shrink & (1 << d):
            index.append(int(begin[d]))
            continue
        b = None if begin_mask & (1 << d) else int(begin[d])
        e = None if end_mask & (1 << d) else int(end[d])
        index.append(slice(b, e, s))
    return x[tuple(index)]


# --- the interpreter ----------------------------------------------------------------------------------------------


class Interpreter:
    """Subset of the TFLite Python interpreter used by microWakeWord streaming models."""

    def __init__(self, model_path: str | Path | None = None, model_content: bytes | None = None, **_: Any) -> None:
        if model_content is None:
            if model_path is None:
                raise ValueError("model_path or model_content")
            model_content = Path(model_path).read_bytes()
        self._graphs = _parse(model_content)
        self._main = self._graphs[0]
        self._variables: dict[str, np.ndarray] = {}
        self._handles: dict[tuple[int, int], str] = {}
        self._initialised: set[int] = set()
        self._inputs: dict[int, np.ndarray] = {}

    def allocate_tensors(self) -> None:
        return None

    def _details(self, index: int) -> dict[str, Any]:
        t = self._main.tensors[index]
        return {
            "index": index,
            "name": t.name,
            "shape": np.asarray(t.shape, dtype=np.int32),
            "dtype": t.dtype,
            "quantization": (
                float(t.scales[0]) if t.scales.size else 0.0,
                int(t.zero_points[0]) if t.zero_points.size else 0,
            ),
            "quantization_parameters": {
                "scales": t.scales.astype(np.float32),
                "zero_points": t.zero_points.astype(np.int32),
                "quantized_dimension": t.qdim,
            },
        }

    def get_input_details(self) -> list[dict[str, Any]]:
        return [self._details(i) for i in self._main.inputs]

    def get_output_details(self) -> list[dict[str, Any]]:
        return [self._details(i) for i in self._main.outputs]

    def set_tensor(self, index: int, value: np.ndarray) -> None:
        t = self._main.tensors[index]
        self._inputs[index] = _dequantize(np.asarray(value).astype(t.dtype).reshape(t.shape), t)

    def get_tensor(self, index: int) -> np.ndarray:
        t = self._main.tensors[index]
        value = self._main.values.get(index)
        if value is None:
            value = np.zeros(t.shape, dtype=np.float64)
        return _to_storage(value, t)

    def invoke(self) -> None:
        g = self._main
        g.values = dict(self._inputs)
        self._run(0)

    # --- execution ---

    def _get(self, gi: int, index: int) -> np.ndarray:
        g = self._graphs[gi]
        if index in g.values:
            return g.values[index]
        const = g.tensors[index].const
        if const is None:
            raise UnsupportedModel(f"tensor {index} ({g.tensors[index].name}) is read before it is written")
        return const

    def _set(self, gi: int, index: int, real: np.ndarray) -> None:
        g = self._graphs[gi]
        g.values[index] = _requantize(np.asarray(real, dtype=np.float64), g.tensors[index])

    def _run(self, gi: int) -> None:
        g = self._graphs[gi]
        for op in g.ops:
            o, name = op.options, op.name
            if name == "CALL_ONCE":
                sub = int(o.scalar(0, "i", 0)) if o else 0
                if sub not in self._initialised:
                    self._initialised.add(sub)
                    self._graphs[sub].values = {}
                    self._run(sub)
            elif name == "VAR_HANDLE":
                self._handles[(gi, op.outputs[0])] = (o.string(1) or o.string(0)) if o else str(op.outputs[0])
            elif name == "READ_VARIABLE":
                key = self._handles[(gi, op.inputs[0])]
                out = g.tensors[op.outputs[0]]
                value = self._variables.get(key)
                self._set(gi, op.outputs[0], value if value is not None else np.zeros(out.shape))
            elif name == "ASSIGN_VARIABLE":
                self._variables[self._handles[(gi, op.inputs[0])]] = self._get(gi, op.inputs[1]).copy()
            elif name == "FULLY_CONNECTED":
                x, w = self._get(gi, op.inputs[0]), self._get(gi, op.inputs[1])
                b = self._get(gi, op.inputs[2]) if len(op.inputs) > 2 and op.inputs[2] >= 0 else None
                y = x.reshape(-1, w.shape[1]) @ w.T + (b if b is not None else 0.0)
                y = _activation(y, o.scalar(0, "b", 0) if o else 0)
                keep = bool(o.scalar(2, "b", 0)) if o else False
                self._set(gi, op.outputs[0], y.reshape((*x.shape[:-1], w.shape[0])) if keep else y)
            elif name in ("DEPTHWISE_CONV_2D", "CONV_2D"):
                b = self._get(gi, op.inputs[2]) if len(op.inputs) > 2 and op.inputs[2] >= 0 else None
                self._set(
                    gi,
                    op.outputs[0],
                    _conv(self._get(gi, op.inputs[0]), self._get(gi, op.inputs[1]), b, o, name == "DEPTHWISE_CONV_2D"),
                )
            elif name == "ADD":
                y = self._get(gi, op.inputs[0]) + self._get(gi, op.inputs[1])
                self._set(gi, op.outputs[0], _activation(y, o.scalar(0, "b", 0) if o else 0))
            elif name in ("MINIMUM", "MAXIMUM"):
                fn = np.minimum if name == "MINIMUM" else np.maximum
                self._set(gi, op.outputs[0], fn(self._get(gi, op.inputs[0]), self._get(gi, op.inputs[1])))
            elif name == "CONCATENATION":
                parts = [self._get(gi, i) for i in op.inputs]
                axis = int(o.scalar(0, "i", 0)) if o else 0
                y = np.concatenate(parts, axis=axis if axis >= 0 else parts[0].ndim + axis)
                self._set(gi, op.outputs[0], _activation(y, o.scalar(1, "b", 0) if o else 0))
            elif name == "RESHAPE":
                out = g.tensors[op.outputs[0]]
                shape = out.shape
                if len(op.inputs) > 1 and g.tensors[op.inputs[1]].const is not None:
                    shape = tuple(int(v) for v in g.tensors[op.inputs[1]].const.reshape(-1))
                self._set(gi, op.outputs[0], self._get(gi, op.inputs[0]).reshape(shape))
            elif name == "STRIDED_SLICE":
                x = self._get(gi, op.inputs[0])
                begin, end, strides = (self._get(gi, i).astype(np.int64) for i in op.inputs[1:4])
                self._set(gi, op.outputs[0], _strided_slice(x, begin, end, strides, o))
            elif name == "LOGISTIC":
                self._set(gi, op.outputs[0], 1.0 / (1.0 + np.exp(-self._get(gi, op.inputs[0]))))
            elif name in ("QUANTIZE", "DEQUANTIZE"):
                self._set(gi, op.outputs[0], self._get(gi, op.inputs[0]))
            else:  # pragma: no cover - _parse refuses unknown ops
                raise UnsupportedModel(name)
