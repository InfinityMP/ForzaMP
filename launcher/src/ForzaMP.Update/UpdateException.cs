// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
namespace ForzaMP.Update;

/// <summary>An update that cannot be installed; the message is for the log and the player.</summary>
public sealed class UpdateException : Exception
{
    public UpdateException()
    {
    }

    public UpdateException(string message)
        : base(message)
    {
    }

    public UpdateException(string message, Exception? innerException)
        : base(message, innerException)
    {
    }

    /// <summary>A rollback could not put every file back: the install is mixed.</summary>
    public bool Incomplete { get; init; }
}
