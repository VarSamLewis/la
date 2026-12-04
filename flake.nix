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

            # Database/backend dependencies
            duckdb

            # Useful CLI tools
            git
          ];

          env = {
            RUST_BACKTRACE = "1";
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
