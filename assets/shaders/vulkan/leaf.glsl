// zc_meshing::LEAF_TILE tags world foliage above the 8-bit atlas index.
bool leafTile(int id) {
    return (id & 0xff00) == 0x100;
}
