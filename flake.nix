{
  description = "La - a functional query language";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    flake-utils.url = "github:numtide/flake-utils";
  };

  outputs =
    {
      self,
      nixpkgs,
      flake-utils,
    }:
    flake-utils.lib.eachDefaultSystem (
      system:
      let
        pkgs = import nixpkgs { inherit system; };
      in
      {
        devShells.default = pkgs.mkShell {
          packages = with pkgs; [
            # Rust toolchain
            cargo
            rustc
            rustfmt
            clippy
            rust-analyzer

            # Build tooling
            pkg-config
            cmake

            # DuckDB CLI is useful for inspecting local databases. The Rust
            # default backend is bundled; linked backend development can use
            # this shell's C++ runtime.
            duckdb

            # Useful CLI tools
            git
            github-cli
            hyperfine
            perf
          ];

          env = {
            RUST_BACKTRACE = "1";
            # duckdb-rs's non-bundled mode links a downloaded/shared DuckDB
            # library, which needs the Nix C++ runtime at execution time.
            LD_LIBRARY_PATH = "${pkgs.lib.makeLibraryPath [ pkgs.stdenv.cc.cc ]}";
          };

          shellHook = ''
            echo "La dev shell"
            echo "  rustc:  $(rustc --version)"
            echo "  cargo:  $(cargo --version)"
            echo "  duckdb: $(duckdb --version)"
          '';
        };
      }
    );
}
