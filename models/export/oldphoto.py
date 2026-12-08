"""Scratch detector from "Bringing Old Photos Back to Life" (MIT, Microsoft) -> ONNX.

Only the detector is used: it marks scratches, creases and tears in a
grayscale copy of the photo. Input: 1 channel in -1..1, sides a multiple of
16. Output: 1 channel, the chance (0..1) that each pixel is damage."""
import sys, types
import torch
from torch import nn
from common import export, load_module, load_weights


class Wrapper(nn.Module):
    def __init__(self, net):
        super().__init__()
        self.net = net

    def forward(self, x):
        return torch.sigmoid(self.net(x))


def main():
    pkg = types.ModuleType("detection_models")
    pkg.__path__ = []
    sys.modules["detection_models"] = pkg
    sync = types.ModuleType("detection_models.sync_batchnorm")
    sync.DataParallelWithCallback = lambda m: m  # multi-GPU training helper, not needed
    sys.modules["detection_models.sync_batchnorm"] = sync
    anti = load_module("oldphotos_antialiasing.py")
    sys.modules["detection_models.antialiasing"] = anti
    arch = load_module("oldphotos_detection_networks.py")
    net = arch.UNet(in_channels=1, out_channels=1, depth=4, conv_num=2, wf=6, padding=True, batch_norm=True,
                    up_mode="upsample", with_tanh=False, sync_bn=False, antialiasing=True)
    net.load_state_dict(load_weights("oldphotos-scratch-detection.pt", "model_state"), strict=True)
    torch.manual_seed(0)
    export(Wrapper(net), torch.rand(1, 1, 256, 320) * 2 - 1, "oldphoto-scratch-detector.onnx", fold=False)


if __name__ == "__main__":
    main()
