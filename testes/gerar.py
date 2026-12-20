"""Gera as IAs pequenas usadas nos testes de "Adicionar IA". Precisa do pacote onnx."""
import os
import numpy as np
import onnx
from onnx import TensorProto as T, helper as h, numpy_helper as nh

here = os.path.dirname(os.path.abspath(__file__))


def save(graph, name):
    m = h.make_model(graph, opset_imports=[h.make_opsetid("", 17)])
    m.ir_version = 8
    onnx.checker.check_model(m)
    onnx.save(m, os.path.join(here, name))


def image(name, dims, ty=T.FLOAT):
    return h.make_tensor_value_info(name, ty, dims)


# Amplia 2x, trabalha de 0 a 255 e exige largura e altura múltiplas de 4.
save(h.make_graph(
    [h.make_node("SpaceToDepth", ["x"], ["s"], blocksize=4),
     h.make_node("DepthToSpace", ["s"], ["d"], blocksize=4, mode="DCR"),
     h.make_node("Resize", ["d", "", "k"], ["r"], mode="linear"),
     h.make_node("Add", ["r", "c"], ["y"])],
    "dobro", [image("x", [1, 3, "altura", "largura"])], [image("y", [1, 3, None, None])],
    [nh.from_array(np.array([1, 1, 2, 2], np.float32), "k"), nh.from_array(np.array(3.0, np.float32), "c")]),
    "dobro_255.onnx")

# Não amplia: só suaviza. Dimensões sem nome, valores de 0 a 1.
save(h.make_graph(
    [h.make_node("AveragePool", ["x"], ["y"], kernel_shape=[3, 3], pads=[1, 1, 1, 1], count_include_pad=0)],
    "limpa", [image("x", [1, 3, None, None])], [image("y", [1, 3, None, None])]),
    "limpeza.onnx")

# Recusadas: tamanho fixo, meia precisão e duas entradas.
save(h.make_graph([h.make_node("Identity", ["x"], ["y"])], "fixa",
                  [image("x", [1, 3, 64, 64])], [image("y", [1, 3, 64, 64])]), "fixa.onnx")
save(h.make_graph([h.make_node("Identity", ["x"], ["y"])], "meia",
                  [image("x", [1, 3, None, None], T.FLOAT16)], [image("y", [1, 3, None, None], T.FLOAT16)]), "meia.onnx")
save(h.make_graph([h.make_node("Add", ["x", "z"], ["y"])], "duas",
                  [image("x", [1, 3, None, None]), image("z", [1, 3, None, None])], [image("y", [1, 3, None, None])]), "duas.onnx")
