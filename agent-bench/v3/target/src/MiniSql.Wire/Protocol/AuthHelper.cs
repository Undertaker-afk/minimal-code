using MiniSql.Core;
using System.Security.Cryptography;
using System.Text;
using SEncoding = System.Text.Encoding;

namespace MiniSql.Wire.Protocol;

/// <summary>
/// HMAC-SHA256 salted challenge authentication helper.
/// The server generates a random salt, sends it to the client, and both sides compute:
/// HMAC-SHA256(key = UTF8(password), data = salt || UTF8(user) || UTF8(database)).
/// </summary>
public static class AuthHelper
{
    /// <summary>Generates a cryptographically random salt.</summary>
    public static byte[] GenerateSalt(int length = WireConstants.AuthSaltLength)
    {
        if (length <= 0) throw new ArgumentOutOfRangeException(nameof(length));
        var salt = new byte[length];
        RandomNumberGenerator.Fill(salt);
        return salt;
    }

    /// <summary>Computes the client proof for the given credentials and challenge salt.</summary>
    public static byte[] ComputeProof(string password, string user, string database, ReadOnlySpan<byte> salt)
    {
        ArgumentNullException.ThrowIfNull(password);
        ArgumentNullException.ThrowIfNull(user);
        ArgumentNullException.ThrowIfNull(database);
        if (password.Length == 0) throw new ArgumentException("password must not be empty", nameof(password));

        if (salt.Length != WireConstants.AuthSaltLength)
            throw new DbException(DbErrorCode.Protocol, $"salt must be {WireConstants.AuthSaltLength} bytes");

        byte[] key = SEncoding.UTF8.GetBytes(password);
        try
        {
            using var hmac = new HMACSHA256(key);
            byte[] userBytes = SEncoding.UTF8.GetBytes(user);
            byte[] dbBytes = SEncoding.UTF8.GetBytes(database);
            var data = new byte[salt.Length + userBytes.Length + dbBytes.Length + 2];
            int offset = 0;
            salt.CopyTo(data);
            offset += salt.Length;
            data[offset++] = 0;
            Buffer.BlockCopy(userBytes, 0, data, offset, userBytes.Length);
            offset += userBytes.Length;
            data[offset++] = 0;
            Buffer.BlockCopy(dbBytes, 0, data, offset, dbBytes.Length);
            return hmac.ComputeHash(data);
        }
        finally
        {
            CryptographicOperations.ZeroMemory(key);
        }
    }

    /// <summary>Constant-time comparison for proofs.</summary>
    public static bool VerifyProof(ReadOnlySpan<byte> expected, ReadOnlySpan<byte> actual)
    {
        if (expected.Length != actual.Length) return false;
        return CryptographicOperations.FixedTimeEquals(expected, actual);
    }
}
