# RS256 Key Generator (rs256keygen)

This simple utility generates RSA key pairs for use with JWT tokens using the RS256 algorithm.

## Usage

```bash
rs256keygen [OPTIONS]
```

### Options

- `--out-pub-key <PATH>`: Output path for the public key PEM file (default: "./pub.key")
- `--out-private-key <PATH>`: Output path for the private key PEM file (default: "./private.key")
- `--length <BITS>`: RSA key length in bits (default: 4096)
- `-h, --help`: Print help information
- `-V, --version`: Print version information

### Example

Generate default RSA keys:
```bash
rs256keygen
```

Generate with custom paths and key length:
```bash
rs256keygen --out-pub-key ./jwt_public.pem --out-private-key ./jwt_private.pem --length 2048
```

The private key is only readable by the current user. An existing private key is never replaced
unless `--force` is given: every token signed with it would be refused. Keys shorter than 2048 bits
are refused.

## Using with Configuration Files

After generating the keys, you can Base64 encode them for use in configuration files:

```bash
base64 < private.key | tr -d '\n'
base64 < pub.key | tr -d '\n'
```

Then add the Base64 encoded keys to your configuration file.
