# C++ reference checkout

This repository does not contain the original C++ implementation. To compare
behavior while porting, clone the upstream next to this repository:

```bash
git clone https://github.com/yvt/openspades.git reference/openspades
git -C reference/openspades checkout ff9b3e71b9ad26dda940923515de8b46f4bba5a5
```

`reference/` is ignored by Git. The pinned commit is the revision this port was
started from:

```
ff9b3e71b9ad26dda940923515de8b46f4bba5a5
```

Set `OPENSPADES_REFERENCE=/path/to/openspades` if you keep the checkout
somewhere else. The reference is read-only: it is never compiled or linked by
this project.
