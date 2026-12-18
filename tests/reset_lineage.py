"""Synthetic SCUD-LAB-001 fixture checker. No disk or runtime authorization."""

from dataclasses import dataclass
import re


@dataclass(frozen=True)
class FileId:
    device: int
    inode: int


@dataclass(frozen=True)
class Backing:
    role: str
    file_id: FileId
    sha256: str


@dataclass(frozen=True)
class PreparedReset:
    backing_chain: tuple[Backing, ...]
    inventory_sha256: str


@dataclass(frozen=True)
class Run:
    kind: str
    run_id: str
    overlay: FileId
    backing_chain: tuple[Backing, ...]
    restored_inventory_sha256: str


def _digest(value: str) -> bool:
    return type(value) is str and re.fullmatch(r"[0-9a-f]{64}", value) is not None


def _file_id(value: FileId) -> bool:
    return (
        type(value) is FileId
        and type(value.device) is int and value.device >= 0
        and type(value.inode) is int and value.inode > 0
    )


def _backing_chain(chain: tuple[Backing, ...]) -> bool:
    if type(chain) is not tuple or not 1 <= len(chain) <= 2:
        return False
    if any(
        type(node) is not Backing or type(node.role) is not str
        or not _file_id(node.file_id) or not _digest(node.sha256)
        for node in chain
    ):
        return False
    return (
        tuple(node.role for node in chain) == ("reset", "vendor")[:len(chain)]
        and len({node.file_id for node in chain}) == len(chain)
        and len({node.sha256 for node in chain}) == len(chain)
    )


def matches_fixture(reset: PreparedReset, runs: tuple[Run, ...]) -> bool:
    """Check modeled restore receipts, not the real disk or the experiment.

    The synthetic seal is declared independently of the run observations.
    Flat and vendor-backed shapes are fixtures, not a limit on eligible
    real backing topologies. This function neither acquires evidence nor
    approves a target, and does not interpret file IDs as paths.
    """
    if (
        type(reset) is not PreparedReset
        or not _backing_chain(reset.backing_chain)
        or not _digest(reset.inventory_sha256)
        or type(runs) is not tuple
        or len(runs) != 2
    ):
        return False

    sealed_files = {node.file_id for node in reset.backing_chain}
    for run in runs:
        if (
            type(run) is not Run
            or type(run.kind) is not str
            or run.kind not in ("cli", "gui")
            or type(run.run_id) is not str
            or not re.fullmatch(r"[a-z0-9][a-z0-9-]{0,63}", run.run_id)
            or not _file_id(run.overlay)
            or run.overlay in sealed_files
            or not _backing_chain(run.backing_chain)
            or run.backing_chain != reset.backing_chain
            or not _digest(run.restored_inventory_sha256)
            or run.restored_inventory_sha256 != reset.inventory_sha256
        ):
            return False

    cli_or_gui, other_run = runs
    return (
        cli_or_gui.kind != other_run.kind
        and cli_or_gui.run_id != other_run.run_id
        and cli_or_gui.overlay != other_run.overlay
    )
